//! Tests the dump, category and Drive pickers, including timeouts, defaults and refusing other users or owner
//! credentials.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rmlx_engine::registry::Registry;
use rmlx_testkit::FakeRemote;
use rmlx_types::{ChatRef, Count, Destination, Entry, OptionValue, Remote, Settings, StoredFile, TgTarget};
use tokio::task::JoinHandle;

use super::dest_press;
use super::remote::{self, Source};
use crate::client::transport::{MessageRef, Sent};
use crate::commands::tasks::destination::resolve;
use crate::dispatch::callback::CallbackError;
use crate::testing::{CHAT, Harness, OWNER, call, press, run};
use crate::ui::render::Rendered;

const DUMPS: &str = r#"LEECH_DUMP_CHATS = "{'films': '-1001|5', 'docs': -1002}""#;

fn dump(name: &str) -> Destination {
    Destination::Telegram { chat: Some(TgTarget::Named(name.into())), copy: None, pm: Some(OWNER) }
}

async fn open(h: &Harness, args: &str, dest: Destination) -> (JoinHandle<Option<Destination>>, MessageRef, Rendered) {
    let (ctx, call) = (Arc::clone(&h.ctx), call(h, OWNER, "x", args).await);
    let task = tokio::spawn(async move { resolve(&ctx, &call, dest).await.unwrap() });
    loop {
        if let Some(Sent::Send { at, rendered, .. }) = h.fake.take().pop() {
            return (task, at, rendered);
        }
        tokio::task::yield_now().await;
    }
}

#[tokio::test]
async fn only_the_sender_picks_and_done_takes_the_ticked_dump() {
    let h = Harness::new(DUMPS).await;
    let (task, at, rendered) = open(&h, "", dump("nope")).await;
    insta::assert_snapshot!("dest_picker_dump", rendered);
    assert_eq!(press(&h, 202, at, "dest:pick:1").await.unwrap_err(), CallbackError::NotYours);
    run(&h.ctx, dest_press, press(&h, OWNER, at, "dest:pick:1").await.unwrap()).await;
    let Some(Sent::Edit { rendered, .. }) = h.fake.take().pop() else { panic!() };
    assert!(rendered.to_string().contains("docs => dest:pick:1]:Success"), "{rendered}");
    run(&h.ctx, dest_press, press(&h, OWNER, at, "dest:done").await.unwrap()).await;
    let chat = Some(TgTarget::Chat(ChatRef { chat: -1002, thread: None }));
    assert_eq!(task.await.unwrap(), Some(Destination::Telegram { chat, copy: None, pm: Some(OWNER) }));
    assert!(matches!(h.fake.take().last(), Some(Sent::Delete(deleted)) if *deleted == at));
}

#[tokio::test]
async fn the_timeout_takes_the_first_and_cancel_submits_nothing() {
    let h = Harness::new(DUMPS).await;
    tokio::time::pause();
    let (task, ..) = open(&h, "", dump("nope")).await;
    tokio::time::advance(Duration::from_secs(61)).await;
    let chat = Some(TgTarget::Chat(ChatRef { chat: -1001, thread: Some(5) }));
    assert_eq!(task.await.unwrap(), Some(Destination::Telegram { chat, copy: None, pm: Some(OWNER) }));
    tokio::time::resume();
    let Some(Sent::Edit { rendered, .. }) = h.fake.take().pop() else { panic!() };
    assert_eq!(rendered.text(), "Nobody pressed Done in time, so the bot uses films.");

    let (task, at, _) = open(&h, "", dump("nope")).await;
    run(&h.ctx, dest_press, press(&h, OWNER, at, "dest:cancel").await.unwrap()).await;
    assert_eq!(task.await.unwrap(), None);
    let Some(Sent::Edit { rendered, .. }) = h.fake.take().pop() else { panic!() };
    assert_eq!(rendered.text(), "The task was cancelled.");
}

#[tokio::test]
async fn the_text_and_the_button_show_the_same_time_left() {
    let h = Harness::new("").await;
    let tr = h.ctx.tr(h.actor(OWNER).await.user).await;
    let page = super::render(&tr, super::Kind::Dump, &["films".into()], 0, None, Duration::from_secs(32)).to_string();
    assert!(page.contains("32s") && page.contains("Done (32)"), "{page}");
}

#[tokio::test]
async fn an_unknown_category_opens_the_category_picker() {
    let h = Harness::new("GDRIVE_ID = \"0AbCdEfGhIjKlMnOpQr\"").await;
    let (cancelled, at, rendered) = open(&h, "-gc nope", Destination::GDrive { id: None, index: None }).await;
    let shown = rendered.to_string();
    assert!(shown.contains("Default") && !shown.contains("Root"), "the same folder is offered once: {shown}");
    run(&h.ctx, dest_press, press(&h, OWNER, at, "dest:cancel").await.unwrap()).await;
    assert_eq!(cancelled.await.unwrap(), None);

    let (owner, mine) = (h.actor(OWNER).await, OptionValue::Str("1ZyXwVuTsRqPoNmLkJi".into()));
    h.ctx.core.set_user_setting(&owner, None, "GDRIVE_ID", Some(mine)).await.unwrap();
    let (task, at, rendered) = open(&h, "-gc nope", Destination::GDrive { id: None, index: None }).await;
    insta::assert_snapshot!("dest_picker_category", rendered);
    run(&h.ctx, dest_press, press(&h, OWNER, at, "dest:pick:1").await.unwrap()).await;
    run(&h.ctx, dest_press, press(&h, OWNER, at, "dest:done").await.unwrap()).await;
    let id = Some("0AbCdEfGhIjKlMnOpQr".into());
    assert_eq!(task.await.unwrap(), Some(Destination::GDrive { id, index: None }));
}

async fn drive_opened(h: &Harness) -> MessageRef {
    loop {
        for sent in h.fake.take() {
            if let Sent::Send { at, .. } = sent {
                return at;
            }
        }
        tokio::task::yield_now().await;
    }
}

async fn drive_pressing(h: &Harness, at: MessageRef, data: &str) {
    let press = loop {
        match press(h, 202, at, data).await {
            Ok(press) => break press,
            Err(CallbackError::Unknown) => tokio::task::yield_now().await,
            Err(error) => panic!("{error}"),
        }
    };
    run(&h.ctx, remote::press, press).await;
}

async fn user_with_a_token() -> Harness {
    let entries: Vec<Entry> = (0..8)
        .map(|n| Entry { name: format!("f{n}"), id: format!("mtp:f{n}"), folder: true, size: None, mime: None })
        .collect();
    let fake = Arc::new(FakeRemote { count: Count::default(), entries, deleted: Mutex::new(vec![]) });
    let mut remotes = Registry::new([]);
    remotes.register(Arc::clone(&fake) as Arc<dyn Remote>);
    let h = Harness::with_remotes("AUTHORIZED_CHATS = \"-100\"", remotes).await;
    let actor = h.actor(202).await;
    let token = serde_pickle::to_vec(
        &BTreeMap::from([("_refresh_token", "r"), ("_token_uri", "https://example.com/token")]),
        serde_pickle::SerOptions::new(),
    )
    .unwrap();
    h.ctx.core.put_user_file(&actor, Some(CHAT), StoredFile::TokenPickle, Some(&token)).await.unwrap();
    h
}

#[tokio::test]
async fn a_pick_on_page_two_takes_the_folder_and_set_as_default_stores_the_users_gdrive_id() {
    let h = user_with_a_token().await;
    let asked = call(&h, 202, "mirror", "").await;
    let ctx = Arc::clone(&h.ctx);
    let task = tokio::spawn(async move { remote::pick(&ctx, &asked, Source::Drive, true).await.unwrap() });
    let at = drive_opened(&h).await;
    drive_pressing(&h, at, "gdq:dr:0").await;
    drive_pressing(&h, at, "gdq:nex").await;
    drive_pressing(&h, at, "gdq:pa:fo 6").await;
    drive_pressing(&h, at, "gdq:cur").await;
    assert_eq!(task.await.unwrap(), Some("mtp:f6".to_owned()));
    assert!(matches!(h.fake.take().last(), Some(Sent::Delete(deleted)) if *deleted == at));

    let asked = call(&h, 202, "mirror", "").await;
    let ctx = Arc::clone(&h.ctx);
    let task = tokio::spawn(async move { remote::pick(&ctx, &asked, Source::Drive, true).await.unwrap() });
    let at = drive_opened(&h).await;
    drive_pressing(&h, at, "gdq:dr:0").await;
    drive_pressing(&h, at, "gdq:def").await;
    let user = h.ctx.config.user(h.actor(202).await.user).await.unwrap();
    assert_eq!(user.get("GDRIVE_ID"), Some(OptionValue::Str("mtp:f0".into())));
    drive_pressing(&h, at, "gdq:cancel").await;
    assert_eq!(task.await.unwrap(), None);
}

#[tokio::test]
async fn a_users_press_for_the_owners_token_is_refused() {
    let h = user_with_a_token().await;
    let asked = call(&h, 202, "mirror", "").await;
    let ctx = Arc::clone(&h.ctx);
    let task = tokio::spawn(async move { remote::pick(&ctx, &asked, Source::Drive, false).await.unwrap() });
    let at = drive_opened(&h).await;
    drive_pressing(&h, at, "gdq:dr:0").await;
    for forged in ["gdq:owner", "gdq:sa"] {
        let press = press(&h, 202, at, forged).await.unwrap();
        assert!(remote::press(Arc::clone(&h.ctx), press).await.is_err(), "{forged}");
    }
    drive_pressing(&h, at, "gdq:cur").await;
    assert_eq!(task.await.unwrap(), Some("mtp:f0".to_owned()));
}

#[tokio::test]
async fn a_users_press_for_the_owners_rclone_config_is_refused() {
    let h = user_with_a_token().await;
    let actor = h.actor(202).await;
    let conf = b"[gd]\ntype = drive\n";
    h.ctx.core.put_user_file(&actor, Some(CHAT), StoredFile::RcloneConf, Some(conf)).await.unwrap();
    let asked = call(&h, 202, "mirror", "").await;
    let ctx = Arc::clone(&h.ctx);
    let task = tokio::spawn(async move { remote::pick(&ctx, &asked, Source::Rclone, false).await.unwrap() });
    let at = drive_opened(&h).await;
    let forged = loop {
        match press(&h, 202, at, "rcq:owner").await {
            Ok(press) => break press,
            Err(CallbackError::Unknown) => tokio::task::yield_now().await,
            Err(error) => panic!("{error}"),
        }
    };
    assert!(remote::press(Arc::clone(&h.ctx), forged).await.is_err());
    let cancel = press(&h, 202, at, "rcq:cancel").await.unwrap();
    run(&h.ctx, remote::press, cancel).await;
    assert_eq!(task.await.unwrap(), None);
}
