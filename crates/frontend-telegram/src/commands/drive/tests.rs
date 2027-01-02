//! Tests of `/count`, `/del` ownership limits, the `/list` menu and Telegraph nodes.

use std::sync::{Arc, Mutex};

use rmlx_engine::registry::Registry;
use rmlx_testkit::FakeRemote;
use rmlx_types::{Count, Entry, Remote};

use super::{count, delete, list};
use crate::client::transport::Sent;
use crate::dispatch::handler::CommandFn;
use crate::testing::{Harness, OWNER, call, press, run, sent};

const LINK: &str = "mtp:1AbCdEfGhIjKlMnOpQrStUvWxYz012345";

async fn harness() -> Harness {
    configured("").await
}

async fn configured(config: &str) -> Harness {
    let fake = FakeRemote {
        count: Count { name: "Season 1".into(), size: 1536, mime: None, files: 2, folders: 1 },
        entries: vec![],
        deleted: Mutex::new(vec![]),
    };
    let mut remotes = Registry::new([]);
    remotes.register(Arc::new(fake) as Arc<dyn Remote>);
    Harness::with_remotes(config, remotes).await
}

#[tokio::test]
async fn a_folder_counts_its_files_and_subfolders() {
    let h = harness().await;
    count(Arc::clone(&h.ctx), call(&h, OWNER, "count", LINK).await).await.unwrap();
    let sent = h.fake.take();
    let [Sent::Send { at: counting, rendered: shown, .. }, Sent::Delete(deleted), Sent::Send { rendered: result, .. }] =
        &sent[..]
    else {
        panic!("{sent:?}")
    };
    assert_eq!(shown.text(), format!("⧉ Counting\n{LINK}"));
    assert_eq!(deleted, counting);
    insta::assert_snapshot!("count_folder", result);
}

#[tokio::test]
async fn a_non_drive_argument_gets_the_usage_text() {
    let h = harness().await;
    count(Arc::clone(&h.ctx), call(&h, OWNER, "count", "https://example.com/x").await).await.unwrap();
    let sent = h.fake.take();
    let [Sent::Send { rendered, .. }] = &sent[..] else { panic!("{sent:?}") };
    insta::assert_snapshot!("count_usage", rendered);
}

#[tokio::test]
async fn a_users_del_outside_their_own_drive_deletes_nothing() {
    let fake = Arc::new(FakeRemote { count: Count::default(), entries: vec![], deleted: Mutex::new(vec![]) });
    let mut remotes = Registry::new([]);
    remotes.register(Arc::clone(&fake) as Arc<dyn Remote>);
    let h = Harness::with_remotes("AUTHORIZED_CHATS = \"-100\"", remotes).await;
    for id in ["tp:1AbCdEfGhIjKlMnOpQr", "sa:1AbCdEfGhIjKlMnOpQr"] {
        let refused = delete(Arc::clone(&h.ctx), call(&h, 202, "del", id).await).await.unwrap_err();
        assert!(format!("{refused:?}").contains("gate.owner_cloud"), "{refused:?}");
    }
    assert!(fake.deleted.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_missing_query_is_refused_and_one_opens_the_options_menu() {
    let h = Harness::new("").await;
    list(Arc::clone(&h.ctx), call(&h, OWNER, "list", "").await).await.unwrap();
    let sent = h.fake.take();
    let [Sent::Send { rendered, .. }] = &sent[..] else { panic!("{sent:?}") };
    assert!(rendered.text().contains("/list holiday photos"), "{rendered}");

    list(Arc::clone(&h.ctx), call(&h, OWNER, "list", "money heist").await).await.unwrap();
    let sent = h.fake.take();
    let [Sent::Send { rendered, .. }] = &sent[..] else { panic!("{sent:?}") };
    insta::assert_snapshot!("list_options", rendered);
}

async fn searched(h: &Harness, options: &str) -> String {
    list(Arc::clone(&h.ctx), call(h, OWNER, "list", "dune").await).await.unwrap();
    let at = *sent(&h.fake.take()[0]).0;
    run(&h.ctx, list::press, press(h, OWNER, at, &format!("gdlist:files:{options}")).await.unwrap()).await;
    sent(h.fake.take().last().unwrap()).1.text()
}

#[tokio::test]
async fn a_search_that_failed_everywhere_is_not_an_empty_one() {
    const DRIVE: &str = "GDRIVE_ID = \"0AbCdEfGhIjKlMnOpQr\"";
    let h = configured(DRIVE).await;
    assert_eq!(searched(&h, "True False").await, "⧉ Nothing found\ndune\nTry fewer words.");
    assert!(searched(&h, "False False").await.ends_with("turn on Inside folders."));
    let unset = searched(&configured("").await, "True False").await;
    assert!(unset.ends_with("Its owner has to set GDRIVE_ID."), "{unset}");
    let failed = searched(&Harness::new(DRIVE).await, "True False").await;
    assert!(failed.starts_with("⧉ The search didn't work\ndune\n"), "{failed}");
}

#[tokio::test]
async fn a_count_that_failed_leaves_no_waiting_message() {
    let h = Harness::new("").await;
    let refused = count(Arc::clone(&h.ctx), call(&h, OWNER, "count", LINK).await).await;
    let done = h.fake.take();
    let at = *sent(&done[0]).0;
    match &done[1..] {
        [Sent::Delete(gone)] => assert!(*gone == at && refused.is_err()),
        [Sent::Edit { message, .. }] => assert!(*message == at && refused.is_ok()),
        other => panic!("{other:?}"),
    }
}

#[test]
fn an_unknown_size_is_left_out() {
    let file = Entry { name: "a.mkv".into(), id: "x".into(), folder: false, size: None, mime: None };
    assert_eq!(super::browser::entry_label(&file), "a.mkv");
    assert!(super::browser::entry_label(&Entry { size: Some(1536), ..file }).starts_with("1.5 KB"));
}

#[tokio::test]
async fn the_page_lists_folders_files_and_shortcuts() {
    let h = Harness::new("").await;
    let tr = h.ctx.tr(h.actor(OWNER).await.user).await;
    let entry = |name: &str, id: &str, folder: bool, size: Option<u64>, mime: Option<&str>| Entry {
        name: name.into(),
        id: id.into(),
        folder,
        size,
        mime: mime.map(Into::into),
    };
    let drive = (
        "Main".to_owned(),
        "https://idx.example/0:".to_owned(),
        vec![
            entry("Season 1", "tp:1AbCdEfGhIjKlMnOpQr", true, None, None),
            entry("Trailer.mp4", "tp:2AbCdEfGhIjKlMnOpQrStU", false, Some(1536), Some("video/mp4")),
            entry("A Shortcut", "tp:3AbCdEfGhIjKlMn", false, None, Some("application/vnd.google-apps.shortcut")),
        ],
    );
    let (pages, n) = list::pages(&tr, "money heist", &[drive]);
    assert_eq!(n, 3);
    insta::assert_snapshot!("list_pages", sorted(&serde_json::Value::from(pages)));
}

fn sorted(value: &serde_json::Value) -> String {
    use serde_json::Value;
    match value {
        Value::Object(map) => {
            let mut keys: Vec<_> = map.iter().collect();
            keys.sort_by_key(|(key, _)| *key);
            let pairs: Vec<_> =
                keys.iter().map(|(key, value)| format!("{}:{}", Value::from(key.as_str()), sorted(value))).collect();
            format!("{{{}}}", pairs.join(","))
        }
        Value::Array(items) => format!("[{}]", items.iter().map(sorted).collect::<Vec<_>>().join(",")),
        other => other.to_string(),
    }
}

#[tokio::test]
async fn with_drive_switched_off_count_and_del_are_refused() {
    let h = configured("DISABLE_GDRIVE = true").await;
    for (command, name) in [(count as CommandFn, "count"), (delete, "del")] {
        let refused = command(Arc::clone(&h.ctx), call(&h, OWNER, name, LINK).await).await.unwrap_err();
        assert!(format!("{refused:?}").contains("gate.gdrive_disabled"), "{refused:?}");
    }
}
