//! Tests `/seedrlink` progress and results, provider failure, the 50-file cut and the missing-credentials reply.

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use rmlx_engine::registry::Registry;
use rmlx_testkit::FakeSeedrLinks;
use rmlx_types::{Link, LinkKind, OptionValue, SeedrLinks, Settings, TaskError};

use super::seedrlink;
use crate::client::transport::Sent;
use crate::testing::{Harness, OWNER, call, flat};

const MAGNET: &str = "magnet:?xt=urn:btih:5a4ce36e";

async fn harness(links: Arc<dyn SeedrLinks>) -> Harness {
    let h = Harness::with_seedr("DISABLE_SEEDR = false", Registry::new([]), links).await;
    let actor = h.actor(OWNER).await;
    h.ctx.core.set_user_setting(&actor, None, "SEEDR_EMAIL", Some(OptionValue::Str("a@b.cd".into()))).await.unwrap();
    h.ctx
        .core
        .set_user_setting(&actor, None, "SEEDR_PASSWORD", Some(OptionValue::Str("hunter2".into())))
        .await
        .unwrap();
    h
}

fn files(count: usize) -> Vec<Link> {
    (0..count)
        .map(|n| Link {
            name: format!("file-{n:02}.mkv"),
            url: format!("https://seedr.example/d/{n}"),
            kind: LinkKind::Cloud,
            size: Some(1024 * (n as u64 + 1)),
        })
        .collect()
}

#[tokio::test]
async fn three_files_show_the_progress_edits_and_the_result() {
    let fake = Arc::new(FakeSeedrLinks {
        lines: vec!["added\tBig Buck Bunny".into(), "download\t40.5\tBig Buck Bunny".into(), "links".into()],
        links: files(3),
    });
    let h = harness(Arc::clone(&fake) as Arc<dyn SeedrLinks>).await;
    seedrlink(Arc::clone(&h.ctx), call(&h, OWNER, "seedrlink", MAGNET).await).await.unwrap();
    let sent = h.fake.take();
    let [
        Sent::Send { rendered: processing, .. },
        Sent::Edit { rendered: added, .. },
        Sent::Edit { rendered: download, .. },
        Sent::Edit { rendered: generating, .. },
        Sent::Edit { rendered: result, .. },
    ] = &sent[..]
    else {
        panic!("{sent:?}")
    };
    assert_eq!(processing.text(), "Sending the link…");
    assert_eq!(flat(&added.text()), "⧉ Seedr ⟩ Added ❯ Name Big Buck Bunny");
    insta::assert_snapshot!("seedr_status", download);
    assert_eq!(generating.text(), "⧉ Seedr ⟩ Making the links…");
    insta::assert_snapshot!("seedr_result", result);
}

#[tokio::test]
async fn a_file_of_unknown_size_shows_no_size() {
    let links = files(1).into_iter().map(|link| Link { size: None, ..link }).collect();
    let h = harness(Arc::new(FakeSeedrLinks { lines: Vec::new(), links }) as Arc<dyn SeedrLinks>).await;
    seedrlink(Arc::clone(&h.ctx), call(&h, OWNER, "seedrlink", MAGNET).await).await.unwrap();
    let sent = h.fake.take();
    let Some(Sent::Edit { rendered, .. }) = sent.last() else { panic!("{sent:?}") };
    let text = rendered.text();
    assert!(text.contains("1. file-00.mkv") && !text.contains("0 B") && !text.contains("Size"), "{text}");
}

#[derive(Debug)]
struct Failing;

#[async_trait]
impl SeedrLinks for Failing {
    async fn links(
        &self,
        _: &str,
        _: &dyn Settings,
        _: &(dyn Fn(String) + Send + Sync),
    ) -> Result<Vec<Link>, TaskError> {
        Err(TaskError::with_args("tg_seedr.error", &[("error", "Seedr is down")], "login failed"))
    }
}

#[tokio::test]
async fn a_failing_provider_stops_the_task() {
    let h = harness(Arc::new(Failing) as Arc<dyn SeedrLinks>).await;
    seedrlink(Arc::clone(&h.ctx), call(&h, OWNER, "seedrlink", MAGNET).await).await.unwrap();
    let sent = h.fake.take();
    let [Sent::Send { .. }, Sent::Edit { rendered: stopped, .. }] = &sent[..] else { panic!("{sent:?}") };
    insta::assert_snapshot!("seedr_stopped", stopped);
}

#[tokio::test]
async fn a_50_file_result_is_cut_with_a_note_and_keeps_every_button() {
    let links: Vec<Link> = (0..50)
        .map(|n| Link {
            name: format!("{}-episode-{:02}", "x".repeat(60), n),
            url: format!("https://seedr.example/d/{n}"),
            kind: LinkKind::Cloud,
            size: Some(1024 * (n as u64 + 1)),
        })
        .collect();
    let fake = Arc::new(FakeSeedrLinks { lines: vec!["links".into()], links });
    let h = harness(Arc::clone(&fake) as Arc<dyn SeedrLinks>).await;
    seedrlink(Arc::clone(&h.ctx), call(&h, OWNER, "seedrlink", MAGNET).await).await.unwrap();
    let sent = h.fake.take();
    let [Sent::Send { .. }, Sent::Edit { .. }, Sent::Edit { rendered: result, .. }] = &sent[..] else {
        panic!("{sent:?}")
    };
    let text = result.text();
    assert!(text.chars().count() <= 4000, "len is {}", text.chars().count());
    assert!(text.ends_with("More files are in the buttons below."), "{text}");
    let buttons: Vec<&str> = result.keyboard().iter().flatten().map(|b| b.text.as_str()).collect();
    assert_eq!(buttons.len(), 50, "{buttons:?}");
    assert_eq!(buttons[49], "File 50");
}

#[derive(Debug, Default)]
struct Never(Mutex<Vec<String>>);

#[async_trait]
impl SeedrLinks for Never {
    async fn links(
        &self,
        link: &str,
        _: &dyn Settings,
        _: &(dyn Fn(String) + Send + Sync),
    ) -> Result<Vec<Link>, TaskError> {
        self.0.lock().unwrap().push(link.to_owned());
        Ok(Vec::new())
    }
}

#[tokio::test]
async fn without_credentials_the_reply_comes_before_the_door() {
    let fake = Arc::new(Never::default());
    let h =
        Harness::with_seedr("DISABLE_SEEDR = false", Registry::new([]), Arc::clone(&fake) as Arc<dyn SeedrLinks>).await;
    seedrlink(Arc::clone(&h.ctx), call(&h, OWNER, "seedrlink", MAGNET).await).await.unwrap();
    let sent = h.fake.take();
    let [Sent::Send { rendered, .. }] = &sent[..] else { panic!("{sent:?}") };
    assert_eq!(
        rendered.text(),
        "Seedr needs your account. Add your Seedr email and password in /usetting, then try again."
    );
    assert!(fake.0.lock().unwrap().is_empty());
}
