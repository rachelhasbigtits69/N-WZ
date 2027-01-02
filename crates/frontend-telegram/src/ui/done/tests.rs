//! Tests each task-end message: success, failure, limits, leech lists, clone, hosts, secret scrubbing and `SAFE_MODE`.

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use rmlx_engine::config::i18n::I18n;
use rmlx_engine::registry::Registry;
use rmlx_types::{
    Accept, ChatRef, CloneStats, Content, Destination, DownloadJob, Downloaded, Downloader, EngineHint, Event,
    FileEntry, FileKind, FileSet, Left, Link, LinkKind, More, OptionValue, Origin, Provider, Seed, SeedLimits, Seeder,
    SentFile, Settings, Source, State, TaskCtx, TaskError, TaskOptions, TaskSpec, UploadJob, Uploaded, Uploader,
};
use tokio_util::sync::CancellationToken;

use super::{Head, clone, hosts, leech, mirror, run, stopped, youtube};
use crate::client::transport::{MessageRef, Sent, TransportError};
use crate::testing::{Harness, OWNER, harness, submit};
use crate::ui::render::{Rendered, Tr};

const TOPIC: ChatRef = ChatRef { chat: -1_001_000_000_001, thread: Some(7) };

struct En;

impl Settings for En {
    fn get(&self, _: &str) -> Option<OptionValue> {
        None
    }
}

pub(super) fn tr() -> Tr {
    Tr::new(Arc::new(I18n::embedded().unwrap()), &En)
}

fn head(kind: &str) -> Head {
    Head {
        name: "Movie.2024.mkv".into(),
        size: 1_610_612_736,
        taken: 3725,
        kind: kind.into(),
        input: "Torrent".into(),
        output: "Telegram".into(),
        engine: "aria2".into(),
        by: Some(OWNER),
        tag: Rendered::new().mention("User", OWNER),
    }
}

async fn sent(h: &Harness) -> (MessageRef, Option<i64>, Rendered) {
    all_sent(h).await.remove(0)
}

async fn all_sent(h: &Harness) -> Vec<(MessageRef, Option<i64>, Rendered)> {
    loop {
        let sends = h.fake.take().into_iter().filter_map(|s| match s {
            Sent::Send { at, reply_to, rendered } => Some((at, reply_to, rendered)),
            _ => None,
        });
        let sends: Vec<_> = sends.collect();
        if !sends.is_empty() {
            return sends;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

#[tokio::test]
async fn each_end_gets_its_notice_in_the_tasks_chat() {
    let h = harness("").await;
    let stop = CancellationToken::new();
    let running = tokio::spawn({
        let (ctx, stop) = (Arc::clone(&h.ctx), stop.clone());
        let events = ctx.core.events();
        async move { run(&ctx, events, &stop).await }
    });
    let owner = h.actor(OWNER).await;
    let id = submit(&h, owner, TOPIC, 5, "magnet:hold").await;
    h.clock.advance(Duration::from_secs(90));
    h.ctx.core.cancel(&owner, Some(TOPIC), id).await.unwrap();
    insta::assert_snapshot!("prompt_cancelled", sent(&h).await.2);
    submit(&h, owner, TOPIC, 6, "magnet:fail").await;
    assert!(sent(&h).await.2.text().contains("No answer in time"));
    let private = ChatRef { chat: OWNER, thread: None };
    submit(&h, owner, private, 7, "magnet:finish").await;
    let (at, reply_to, rendered) = sent(&h).await;
    assert_eq!((at.chat, reply_to), (private, Some(7)));
    insta::assert_snapshot!("prompt_done", rendered);
    stop.cancel();
    running.await.unwrap();
}

#[tokio::test]
async fn a_web_task_is_told_in_its_owners_pm_from_start_to_end() {
    let h = harness("").await;
    let stop = CancellationToken::new();
    let running = tokio::spawn({
        let (ctx, events, stop) = (Arc::clone(&h.ctx), h.ctx.core.events(), stop.clone());
        async move { run(&ctx, events, &stop).await }
    });
    let owner = h.actor(OWNER).await;
    for (source, end) in [("magnet:finish", "finish.bin"), ("magnet:fail", "No answer in time")] {
        let spec = TaskSpec {
            owner: owner.user,
            origin: Origin::Web { session: rmlx_types::Secret::new("s") },
            source: Source::Magnet(source.into()),
            engine: EngineHint::Auto,
            opts: TaskOptions { name: Some("task-web.bin".into()), ..TaskOptions::default() },
            dest: Destination::leech(),
        };
        h.ctx.core.submit(&owner, None, spec).await.unwrap();
        let mut seen = Vec::new();
        while seen.len() < 2 {
            seen.extend(all_sent(&h).await);
        }
        assert_eq!(seen.len(), 2, "one message at the start and one at the end");
        let ((start, none, started), (at, reply_to, ended)) = (&seen[0], &seen[1]);
        assert_eq!((start.chat.chat, at.chat.chat, *none, *reply_to), (OWNER, OWNER, None, Some(start.id)));
        if end == "finish.bin" {
            insta::assert_snapshot!("done_web_started", started);
        }
        assert!(ended.text().contains(end), "{ended}");
    }
    stop.cancel();
    running.await.unwrap();
}

#[tokio::test]
async fn a_notice_telegram_makes_wait_comes_later() {
    let h = harness("").await;
    let owner = h.actor(OWNER).await;
    let id = submit(&h, owner, TOPIC, 5, "magnet:hold").await;
    let info = h.ctx.core.task(id).unwrap();
    h.fake.fail_next(TOPIC.chat, TransportError::Flood(Duration::from_millis(50)));
    super::stop_notice(&h.ctx, &info, "DL", "why".into()).await.unwrap_err();
    let later = tokio::time::timeout(Duration::from_secs(5), sent(&h)).await.expect("the notice is sent again");
    assert_eq!((later.0.chat, later.1), (TOPIC, Some(5)));
}

#[tokio::test]
async fn a_message_still_waiting_at_a_restart_is_sent_once_after_it() {
    for error in [TransportError::Flood(Duration::from_secs(3600)), TransportError::Failed("no network".into())] {
        let h = harness("").await;
        let owner = h.actor(OWNER).await;
        let id = submit(&h, owner, TOPIC, 5, "magnet:hold").await;
        let info = h.ctx.core.task(id).unwrap();
        h.fake.fail_next(TOPIC.chat, error);
        super::stop_notice(&h.ctx, &info, "DL", "why".into()).await.unwrap_err();
        let stopped = CancellationToken::new();
        stopped.cancel();
        run(&h.ctx, h.ctx.core.events(), &stopped).await;
        let sent = tokio::time::timeout(Duration::from_secs(5), all_sent(&h)).await.expect("sent after the restart");
        assert_eq!((sent.len(), sent[0].0.chat, sent[0].1), (1, TOPIC, Some(5)));
        assert!(sent[0].2.text().contains("why"));
        while std::fs::read_dir(h.ctx.data.join("unsent")).unwrap().next().is_some() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        run(&h.ctx, h.ctx.core.events(), &stopped).await;
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(h.fake.take().is_empty(), "only once");
    }
}

#[tokio::test]
async fn a_task_that_ended_just_before_the_stop_is_still_reported() {
    let h = harness("").await;
    let (events, mut ends) = (h.ctx.core.events(), h.ctx.core.events());
    let owner = h.actor(OWNER).await;
    submit(&h, owner, TOPIC, 6, "magnet:fail").await;
    while !matches!(*ends.recv().await.unwrap(), Event::TaskFailed { .. }) {}
    let stopped = CancellationToken::new();
    stopped.cancel();
    run(&h.ctx, events, &stopped).await;
    assert!(sent(&h).await.2.text().contains("No answer in time"));
}

#[tokio::test]
async fn a_failure_read_only_after_the_task_ended_is_still_reported() {
    let h = harness("").await;
    let (events, mut ends) = (h.ctx.core.events(), h.ctx.core.events());
    let owner = h.actor(OWNER).await;
    submit(&h, owner, TOPIC, 6, "magnet:fail").await;
    while !matches!(*ends.recv().await.unwrap(), Event::TaskFailed { .. }) {}
    let stop = CancellationToken::new();
    let running = tokio::spawn({
        let (ctx, stop) = (Arc::clone(&h.ctx), stop.clone());
        async move { run(&ctx, events, &stop).await }
    });
    assert!(sent(&h).await.2.text().contains("No answer in time"), "a busy loop read TaskAdded too late");
    stop.cancel();
    running.await.unwrap();
}

#[test]
fn a_mirrored_file_gets_its_links_as_buttons() {
    let link = |kind, url: &str| Link { name: "Movie.2024.mkv".into(), url: url.into(), kind, size: None };
    let up = Uploaded {
        links: vec![
            link(LinkKind::Cloud, "https://drive.google.com/uc?id=1&export=download"),
            link(LinkKind::Index, "https://index.example/Movie.2024.mkv"),
            link(LinkKind::View, "https://index.example/Movie.2024.mkv?a=view"),
        ],
        content: Some(Content::Mime("video/x-matroska".into())),
        file_count: 1,
        ..Uploaded::default()
    };
    insta::assert_snapshot!("done_mirror_file", mirror::render(&tr(), &head("Mirror"), &up, true, true));
}

#[test]
fn a_leech_in_a_group_lists_its_files() {
    let file = |n: i64, name: &str| SentFile {
        name: name.into(),
        chat: Some(TOPIC),
        message: n,
        link: Some(format!("https://t.me/c/1000000001/{n}")),
    };
    let up = Uploaded {
        files: vec![file(10, "a.mkv"), file(11, "<b>x</b>"), file(12, "c.srt")],
        file_count: 4,
        corrupted: 1,
        ..Uploaded::default()
    };
    let media = |n: Option<u8>| leech::Media {
        store: "https://t.me/rmlx?start=file_1a2b3c".into(),
        direct: n.map(|n| (format!("https://b.example/xstrm/t{n}"), format!("https://b.example/dl/t{n}"))),
    };
    let store = vec![Some(media(Some(1))), Some(media(None)), None];
    let messages = leech::messages(&tr(), (&head("Leech"), &head("Leech"), "Finished"), &up, false, true, &store);
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].0, leech::To::Origin);
    insta::assert_snapshot!("done_leech_group", messages[0].1);
}

#[test]
fn a_full_copy_shows_its_counts_and_a_view_button() {
    let head = Head { engine: String::new(), ..head("Clone") };
    let up = Uploaded {
        links: vec![Link {
            name: "Movie.2024.mkv".into(),
            url: "https://t.me/c/1000000001/40".into(),
            kind: LinkKind::Telegram,
            size: None,
        }],
        clone: Some(CloneStats {
            copied: 12,
            asked: 12,
            destinations: 2,
            base: "https://t.me/c/1000000001".into(),
            ..CloneStats::default()
        }),
        ..Uploaded::default()
    };
    insta::assert_snapshot!("done_clone_full", clone::render(&tr(), &head, &up, true, true));
}

#[test]
fn restricted_runs_come_three_at_a_time_and_nothing_copied_says_so() {
    let head = Head { engine: String::new(), ..head("Clone") };
    let up = Uploaded {
        clone: Some(CloneStats {
            asked: 5,
            destinations: 1,
            restricted: vec![3, 5, 7, 9, 11],
            base: "https://t.me/c/1000000001".into(),
            ..CloneStats::default()
        }),
        ..Uploaded::default()
    };
    insta::assert_snapshot!("done_clone_restricted", clone::render(&tr(), &head, &up, true, true));
}

#[test]
fn done_youtube() {
    let link = |url: &str| Link { name: "Movie.2024.mkv".into(), url: url.into(), kind: LinkKind::View, size: None };
    let video = Uploaded {
        links: vec![link("https://www.youtube.com/watch?v=dQw4w9WgXcQ")],
        content: Some(Content::Mime("video".into())),
        file_count: 1,
        ..Uploaded::default()
    };
    insta::assert_snapshot!("done_youtube_video", youtube::render(&tr(), &head("Mirror"), &video));
    let playlist = Uploaded {
        links: vec![link("https://www.youtube.com/playlist?list=PL1234")],
        content: Some(Content::Folder),
        file_count: 3,
        ..Uploaded::default()
    };
    insta::assert_snapshot!("done_youtube_playlist", youtube::render(&tr(), &head("Mirror"), &playlist));
}

#[test]
fn an_upload_failure_shows_its_reason() {
    let rendered = stopped::render(&tr(), &head("Leech"), "UP", "The chat was not found.".into());
    insta::assert_snapshot!("done_upload_error", rendered);
}

#[test]
fn a_size_limit_is_named_with_its_size() {
    let args = [("name", "Torrent"), ("limit", "2"), ("bytes", "2147483648")];
    assert_eq!(super::breached("gate.size_limit", &args), Some(("Torrent", 2 << 30)));
    assert_eq!(super::breached("gate.storage_limit", &args), None, "a full disk has its own sentence");
    let why = super::limit_text(&tr(), "Torrent", 2 << 30);
    let rendered = stopped::render(&tr(), &head("Mirror"), "DL", why);
    insta::assert_snapshot!("done_limit_breached", rendered);
}

#[test]
fn a_task_started_in_a_group_is_announced_in_pm() {
    insta::assert_snapshot!("done_started", stopped::started(&tr(), "https://t.me/c/1000000001/7/5"));
}

struct Ends;

impl Provider for Ends {
    fn id(&self) -> &str {
        "ends"
    }
}

#[async_trait]
impl Downloader for Ends {
    fn accepts(&self, _: &Source, _: &EngineHint) -> Accept {
        Accept::Yes(1)
    }

    async fn download(&self, _: &DownloadJob, ctx: &TaskCtx) -> Result<Downloaded, TaskError> {
        tokio::fs::create_dir_all(&ctx.folder).await.unwrap();
        tokio::fs::write(ctx.folder.join("a.mkv"), b"x").await.unwrap();
        let files = FileSet::from(vec![FileEntry::new("a.mkv", 1, FileKind::Video)]);
        Ok(Downloaded { files, seed: Some(Box::new(Ends)), more: None })
    }
}

#[async_trait]
impl Seeder for Ends {
    async fn seed(self: Box<Self>, _: SeedLimits, ctx: &TaskCtx) -> Result<(), TaskError> {
        ctx.cancel.cancelled().await;
        Err(TaskError::Cancelled)
    }
}

#[async_trait]
impl Uploader for Ends {
    fn accepts(&self, _: &Destination) -> Accept {
        Accept::Yes(1)
    }

    async fn upload(&self, job: &UploadJob, _: &TaskCtx) -> Result<Uploaded, TaskError> {
        let name = "a.mkv".to_owned();
        Ok(match job.dest {
            Destination::Telegram { .. } => Uploaded {
                files: vec![SentFile { name, chat: Some(TOPIC), message: 40, link: Some(LEECHED.into()) }],
                file_count: 1,
                ..Uploaded::default()
            },
            _ => Uploaded {
                links: vec![Link { name, url: MIRRORED.into(), kind: LinkKind::Cloud, size: Some(1) }],
                content: Some(Content::Mime("video/x-matroska".into())),
                file_count: 1,
                ..Uploaded::default()
            },
        })
    }
}

const LEECHED: &str = "https://t.me/c/1000000001/40";
const MIRRORED: &str = "https://drive.google.com/uc?id=1&export=download";

#[tokio::test]
async fn an_uploaders_result_reaches_the_completion_before_seeding_ends() {
    let (mut downloaders, mut uploaders) = (Registry::<dyn Downloader>::new([]), Registry::<dyn Uploader>::new([]));
    downloaders.register(Arc::new(Ends));
    uploaders.register(Arc::new(Ends));
    let h = Harness::with_providers("", downloaders, uploaders).await;
    let stop = CancellationToken::new();
    let running = tokio::spawn({
        let (ctx, stop) = (Arc::clone(&h.ctx), stop.clone());
        let events = ctx.core.events();
        async move { run(&ctx, events, &stop).await }
    });
    let owner = h.actor(OWNER).await;
    for (message, dest, url) in
        [(5, Destination::leech(), LEECHED), (6, Destination::GDrive { id: None, index: None }, MIRRORED)]
    {
        let spec = TaskSpec {
            owner: owner.user,
            origin: Origin::Telegram { chat: TOPIC, message },
            source: Source::Magnet("magnet:x".into()),
            engine: EngineHint::Auto,
            opts: TaskOptions { seed: Some(Seed { ratio: None, minutes: None }), ..TaskOptions::default() },
            dest,
        };
        let id = h.ctx.core.submit(&owner, Some(TOPIC), spec).await.unwrap();
        let (at, reply_to, rendered) = sent(&h).await;
        assert_eq!((at.chat, reply_to), (TOPIC, Some(message)));
        assert!(rendered.to_string().contains(url), "{rendered}");
        while h.ctx.core.task(id).is_some_and(|t| t.state != State::Seeding) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert_eq!(h.ctx.core.task(id).map(|t| t.state), Some(State::Seeding));
    }
    stop.cancel();
    running.await.unwrap();
}

#[tokio::test]
async fn safe_mode_tells_the_group_neither_name_nor_link_and_sends_them_to_pm() {
    let (mut downloaders, mut uploaders) = (Registry::<dyn Downloader>::new([]), Registry::<dyn Uploader>::new([]));
    downloaders.register(Arc::new(Ends));
    uploaders.register(Arc::new(Ends));
    let h = Harness::with_providers("SAFE_MODE = true\nSOURCE_LINK = true", downloaders, uploaders).await;
    let stop = CancellationToken::new();
    let running = tokio::spawn({
        let (ctx, stop) = (Arc::clone(&h.ctx), stop.clone());
        let events = ctx.core.events();
        async move { run(&ctx, events, &stop).await }
    });
    let owner = h.actor(OWNER).await;
    for (message, dest, url) in
        [(5, Destination::leech(), LEECHED), (6, Destination::GDrive { id: None, index: None }, MIRRORED)]
    {
        let spec = TaskSpec {
            owner: owner.user,
            origin: Origin::Telegram { chat: TOPIC, message },
            source: Source::Magnet("magnet:?xt=urn:btih:abc".into()),
            engine: EngineHint::Auto,
            opts: TaskOptions { name: Some("a.mkv".into()), ..TaskOptions::default() },
            dest,
        };
        h.ctx.core.submit(&owner, Some(TOPIC), spec).await.unwrap();
        let (mut group, mut pm) = (String::new(), String::new());
        while group.is_empty() || !pm.contains(url) {
            for (at, _, rendered) in all_sent(&h).await {
                let text = format!("{rendered} {:?}", rendered.keyboard());
                if at.chat == TOPIC { group.push_str(&text) } else { pm.push_str(&text) }
            }
        }
        for hidden in ["a.mkv", "btih:abc", url] {
            assert!(!group.contains(hidden), "{hidden} in {group}");
        }
        assert!(pm.contains("a.mkv") && pm.contains(url) && pm.contains("btih:abc"), "{pm}");
    }
    stop.cancel();
    running.await.unwrap();

    let h = harness("SAFE_MODE = true").await;
    let stop = CancellationToken::new();
    let running = tokio::spawn({
        let (ctx, stop) = (Arc::clone(&h.ctx), stop.clone());
        let events = ctx.core.events();
        async move { run(&ctx, events, &stop).await }
    });
    let owner = h.actor(OWNER).await;
    submit(&h, owner, TOPIC, 7, "magnet:fail").await;
    let (_, _, failed) = sent(&h).await;
    let id = submit(&h, owner, TOPIC, 8, "magnet:hold").await;
    h.ctx.core.cancel(&owner, Some(TOPIC), id).await.unwrap();
    let (_, _, cancelled) = sent(&h).await;
    for text in [failed.to_string(), cancelled.to_string()] {
        assert!(!["task-7", "task-8", "magnet:"].iter().any(|hidden| text.contains(hidden)), "{text}");
    }
    stop.cancel();
    running.await.unwrap();
}

struct Dies;

impl Provider for Dies {
    fn id(&self) -> &str {
        "torrent"
    }
}

#[async_trait]
impl Downloader for Dies {
    fn accepts(&self, _: &Source, _: &EngineHint) -> Accept {
        Accept::Yes(1)
    }

    async fn download(&self, _: &DownloadJob, ctx: &TaskCtx) -> Result<Downloaded, TaskError> {
        ctx.progress.update_detail(|d| d.name = "Show".into());
        tokio::fs::write(ctx.folder.join("a.mkv"), b"x").await.unwrap();
        let files = FileSet::from(vec![FileEntry::new("a.mkv", 1, FileKind::Video)]);
        Ok(Downloaded { files, seed: None, more: Some(Box::new(Dies)) })
    }
}

#[async_trait]
impl More for Dies {
    fn left(&self) -> Left {
        Left::default()
    }

    async fn next(self: Box<Self>, _: &TaskCtx) -> Result<Downloaded, TaskError> {
        Err(TaskError::failed("torrent.dead", ""))
    }
}

#[tokio::test]
async fn a_leech_that_fails_in_a_later_round_lists_what_it_sent_then_says_why_it_stopped() {
    for safe in [false, true] {
        let (mut downloaders, mut uploaders) = (Registry::<dyn Downloader>::new([]), Registry::<dyn Uploader>::new([]));
        downloaders.register(Arc::new(Dies));
        uploaders.register(Arc::new(Ends));
        let h = Harness::with_providers(&format!("SAFE_MODE = {safe}"), downloaders, uploaders).await;
        let stop = CancellationToken::new();
        let running = tokio::spawn({
            let (ctx, stop) = (Arc::clone(&h.ctx), stop.clone());
            let events = ctx.core.events();
            async move { run(&ctx, events, &stop).await }
        });
        let owner = h.actor(OWNER).await;
        submit_leech(&h, owner, 5).await;
        let (mut group, mut pm) = (Vec::new(), String::new());
        while !group.last().is_some_and(|text: &String| text.contains("sharing this torrent")) {
            for (at, _, rendered) in all_sent(&h).await {
                if at.chat == TOPIC { group.push(rendered.to_string()) } else { pm.push_str(&rendered.to_string()) }
            }
        }
        assert_eq!(group.len(), 2, "{group:?}");
        assert!(group[0].contains("Part Sent") && !group[0].contains("Finished"), "{group:?}");
        let listed = if safe { &pm } else { &group[0] };
        assert!(listed.contains(LEECHED) && listed.contains("a.mkv"), "{listed}");
        assert!(!safe || !group.concat().contains("a.mkv") && !group.concat().contains(LEECHED), "{group:?}");
        stop.cancel();
        running.await.unwrap();
    }
}

async fn submit_leech(h: &Harness, owner: rmlx_types::Actor, message: i64) {
    let spec = TaskSpec {
        owner: owner.user,
        origin: Origin::Telegram { chat: TOPIC, message },
        source: Source::Magnet("magnet:x".into()),
        engine: EngineHint::Auto,
        opts: TaskOptions::default(),
        dest: Destination::leech(),
    };
    h.ctx.core.submit(&owner, Some(TOPIC), spec).await.unwrap();
}

fn hosts_result() -> Uploaded {
    let link = |name: &str, url: &str| Link { name: name.into(), url: url.into(), kind: LinkKind::Cloud, size: None };
    Uploaded {
        links: vec![link("Gofile Link", "https://gofile.io/d/abc")],
        content: Some(Content::Folder),
        file_count: 3,
        folder_count: 1,
        failed: vec![("Pixeldrain".into(), "Invalid API key".into())],
        ..Uploaded::default()
    }
}

#[test]
fn two_hosts_one_failed_gives_a_link_button_and_the_error_line() {
    insta::assert_snapshot!("done_hosts", hosts::render(&tr(), &head("File hosts"), &hosts_result(), true, true));
}

#[tokio::test]
async fn a_hosts_error_never_carries_the_users_key() {
    let h = harness("").await;
    let me = h.actor(OWNER).await;
    let key = OptionValue::Str("pd-key-1234".into());
    h.ctx.core.set_user_setting(&me, None, "PIXELDRAIN_KEY", Some(key)).await.unwrap();
    let mut up = hosts_result();
    up.failed = vec![("Pixeldrain".into(), "401 from https://pixeldrain.com/api?key=pd-key-1234".into())];
    let shown = hosts::scrubbed(&h.ctx, me.user, &up).await;
    assert_eq!(shown.failed[0].1, "401 from https://pixeldrain.com/api?key=***");
}
