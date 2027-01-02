//! Tests that `/gdclean` deletes only the confirmed pending entry, ignores other users, and renders paging and picker
//! views.

use std::sync::{Arc, Mutex};

use rmlx_engine::registry::Registry;
use rmlx_testkit::FakeRemote;
use rmlx_types::{Count, Entry, Remote, RemoteRef};

use super::{gdclean, press as pressed};
use crate::client::transport::{MessageRef, Sent};
use crate::dispatch::callback::CallbackError;
use crate::dispatch::handler::Press;
use crate::testing::{Harness, OWNER, call, press, run};
use crate::ui::render::Rendered;

const LINK: &str = "mtp:1AbCdEfGhIjKlMnOpQrStUvWxYz012345";
const OWNER_LINK: &str = "tp:1AbCdEfGhIjKlMnOpQrStUvWxYz012345";

async fn harness(entries: Vec<Entry>) -> (Harness, Arc<FakeRemote>) {
    let fake = Arc::new(FakeRemote { count: Count::default(), entries, deleted: Mutex::new(vec![]) });
    let mut remotes = Registry::new([]);
    remotes.register(Arc::clone(&fake) as Arc<dyn Remote>);
    (Harness::with_remotes("", remotes).await, fake)
}

async fn opened(h: &Harness) -> (MessageRef, Rendered) {
    loop {
        for done in h.fake.take() {
            if let Sent::Send { at, rendered, .. } = done {
                return (at, rendered);
            }
        }
        tokio::task::yield_now().await;
    }
}

async fn press_once(h: &Harness, from: i64, at: MessageRef, data: &str) -> Result<Press, CallbackError> {
    loop {
        match press(h, from, at, data).await {
            Ok(press) => return Ok(press),
            Err(CallbackError::Unknown) => tokio::task::yield_now().await,
            Err(error) => return Err(error),
        }
    }
}

#[tokio::test]
async fn a_del_press_deletes_nothing_and_confirm_deletes_only_the_pending_entry() {
    let file = |name: &str, id: &str| Entry {
        name: name.into(),
        id: id.into(),
        folder: false,
        size: Some(1536),
        mime: Some("video/mp4".into()),
    };
    let (h, fake) = harness(vec![file("File A", "mtp:a"), file("File B", "mtp:b")]).await;
    let task = tokio::spawn(gdclean(Arc::clone(&h.ctx), call(&h, OWNER, "gdclean", LINK).await));
    let (at, _) = opened(&h).await;

    assert_eq!(press(&h, 7, at, "gdclean:del:1").await.unwrap_err(), CallbackError::NotYours);
    assert!(fake.deleted.lock().unwrap().is_empty());

    run(&h.ctx, pressed, press_once(&h, OWNER, at, "gdclean:del:1").await.unwrap()).await;
    assert!(fake.deleted.lock().unwrap().is_empty());
    let sent = h.fake.take();
    let [Sent::Answer { .. }, Sent::Edit { rendered, .. }] = &sent[..] else { panic!("{sent:?}") };
    assert_eq!(rendered.text(), "⧉ Delete this file?\nFile B\n1.5 KB  ·  this can't be undone");

    run(&h.ctx, pressed, press_once(&h, OWNER, at, "gdclean:confirm").await.unwrap()).await;
    assert_eq!(*fake.deleted.lock().unwrap(), [RemoteRef::Drive("mtp:b".into())]);
    let answers = h.fake.take().into_iter().filter(|sent| matches!(sent, Sent::Answer { .. })).count();
    assert_eq!(answers, 1, "a press is answered once");

    run(&h.ctx, pressed, press_once(&h, OWNER, at, "gdclean:cancel").await.unwrap()).await;
    task.await.unwrap().unwrap();
    let sent = h.fake.take();
    let [Sent::Answer { .. }, Sent::Delete(deleted)] = &sent[..] else { panic!("{sent:?}") };
    assert_eq!(*deleted, at);
}

#[tokio::test]
async fn the_browser_page_with_seven_items_shows_the_paging() {
    let folder = |name: &str| Entry {
        name: name.into(),
        id: format!("tp:{name}"),
        folder: true,
        size: None,
        mime: Some("application/vnd.google-apps.folder".into()),
    };
    let file = |name: &str| Entry {
        name: name.into(),
        id: format!("tp:{name}"),
        folder: false,
        size: Some(1536),
        mime: Some("video/mp4".into()),
    };
    let entries =
        (1..=7).map(|n| if n % 2 == 0 { file(&format!("File {n}")) } else { folder(&format!("Folder {n}")) }).collect();
    let (h, _) = harness(entries).await;
    let task = tokio::spawn(gdclean(Arc::clone(&h.ctx), call(&h, OWNER, "gdclean", OWNER_LINK).await));
    let (at, rendered) = opened(&h).await;
    insta::assert_snapshot!("gdclean_browser", rendered);
    run(&h.ctx, pressed, press_once(&h, OWNER, at, "gdclean:cancel").await.unwrap()).await;
    task.await.unwrap().unwrap();
}

#[tokio::test]
async fn the_picker_the_confirm_question_and_an_error() {
    let h = harness(vec![]).await.0;
    let tr = h.ctx.tr(h.actor(OWNER).await.user).await;
    let cats = vec![
        ("Default".to_owned(), "tp:1AbCdEfGhIjKlMnOpQrStUvWxYz012345".to_owned()),
        ("TV Shows".to_owned(), "tp:2AbCdEfGhIjKlMnOpQrStUvWxYz012345".to_owned()),
    ];
    insta::assert_snapshot!("gdclean_picker", super::view::picker_page(&tr, &cats, 1, true));
    let entry = Entry {
        name: "File B".into(),
        id: "mtp:b".into(),
        folder: false,
        size: Some(1536),
        mime: Some("video/mp4".into()),
    };
    insta::assert_snapshot!("gdclean_confirm", super::view::confirm(&tr, &entry));
    insta::assert_snapshot!("gdclean_error", super::view::failed(&tr, "boom".into()));
}

fn default_folder() -> String {
    format!("GDRIVE_ID = \"{OWNER_LINK}\"")
}

async fn picker(config: &str) -> (Harness, tokio::task::JoinHandle<()>, MessageRef, Rendered) {
    let fake = Arc::new(FakeRemote { count: Count::default(), entries: vec![], deleted: Mutex::new(vec![]) });
    let mut remotes = Registry::new([]);
    remotes.register(fake as Arc<dyn Remote>);
    let h = Harness::with_remotes(config, remotes).await;
    let run = gdclean(Arc::clone(&h.ctx), call(&h, OWNER, "gdclean", "").await);
    let task = tokio::spawn(async move { run.await.unwrap() });
    let (at, page) = opened(&h).await;
    (h, task, at, page)
}

#[tokio::test]
async fn the_default_folder_can_be_started_at_once() {
    let (h, task, at, page) = picker(&default_folder()).await;
    assert!(page.keyboard().iter().flatten().any(|b| b.text == "Open"), "{page}");
    run(&h.ctx, pressed, press_once(&h, OWNER, at, "gdclean:cstart").await.unwrap()).await;
    let (browser, page) = opened(&h).await;
    assert!(page.text().contains(OWNER_LINK.trim_start_matches("tp:")), "{page}");
    run(&h.ctx, pressed, press_once(&h, OWNER, browser, "gdclean:cancel").await.unwrap()).await;
    task.await.unwrap();

    let (h, task, at, page) = picker("").await;
    assert!(!page.keyboard().iter().flatten().any(|b| b.text == "Open"), "no ID: {page}");
    run(&h.ctx, pressed, press_once(&h, OWNER, at, "gdclean:ccancel").await.unwrap()).await;
    task.await.unwrap();
}

#[tokio::test]
async fn a_picked_category_that_isnt_started_opens_nothing() {
    let (h, task, at, _) = picker(&default_folder()).await;
    run(&h.ctx, pressed, press_once(&h, OWNER, at, "gdclean:cat:0").await.unwrap()).await;
    h.fake.take();
    tokio::time::pause();
    tokio::time::timeout(super::PICK * 2, task).await.expect("no browser opens").unwrap();
    let sent = h.fake.take();
    let [Sent::Delete(_), Sent::Send { rendered, .. }] = &sent[..] else { panic!("{sent:?}") };
    assert_eq!(rendered.text(), "⧉ Nothing was chosen, so nothing was deleted");
}
