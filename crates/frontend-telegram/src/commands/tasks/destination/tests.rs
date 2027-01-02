//! Tests how dump names, ids, usernames, categories and user tokens resolve to destinations.

use rmlx_types::{ChatRef, Destination, OptionValue, TgTarget};

use super::resolve;
use crate::client::transport::Sent;
use crate::testing::{Harness, OWNER, call};

const DUMPS: &str = r#"LEECH_DUMP_CHATS = "{'films': '-1001|5', 'chan': '@chan', 'mine': -1009}""#;

fn leech(chat: Option<TgTarget>, copy: Option<TgTarget>) -> Destination {
    Destination::Telegram { chat, copy, pm: Some(OWNER) }
}

fn named(name: &str) -> Option<TgTarget> {
    Some(TgTarget::Named(name.into()))
}

fn chat(chat: i64, thread: Option<i64>) -> Option<TgTarget> {
    Some(TgTarget::Chat(ChatRef { chat, thread }))
}

async fn set(h: &Harness, key: &str, value: &str) {
    let owner = h.actor(OWNER).await;
    h.ctx.core.set_user_setting(&owner, None, key, Some(OptionValue::Str(value.into()))).await.unwrap();
}

async fn resolved(h: &Harness, args: &str, dest: Destination) -> Option<Destination> {
    resolve(&h.ctx, &call(h, OWNER, "x", args).await, dest).await.unwrap()
}

#[tokio::test]
async fn dump_names_ids_usernames_and_pm_become_chats() {
    let h = Harness::new(DUMPS).await;
    set(&h, "LEECH_DUMP_CHATS", "{'mine': '-1002', 'own': '-1003|7'}").await;
    set(&h, "UPLOAD_PATHS", "{'up': '-1004|2'}").await;
    let cases = [
        (named("films"), chat(-1001, Some(5))),
        (named("chan"), Some(TgTarget::Username { name: "chan".into(), thread: None })),
        (named("mine"), chat(-1002, None)),
        (named("own"), chat(-1003, Some(7))),
        (chat(-1005, Some(1)), chat(-1005, Some(1))),
    ];
    for (given, want) in cases {
        let got = resolved(&h, "", leech(given.clone(), None)).await;
        assert_eq!(got, Some(leech(want, None)), "{given:?}");
    }
    let copies = [
        (Some(TgTarget::Pm), chat(OWNER, None)),
        (named("up"), chat(-1004, Some(2))),
        (named("name|3"), Some(TgTarget::Username { name: "name".into(), thread: Some(3) })),
    ];
    for (given, want) in copies {
        assert_eq!(resolved(&h, "", leech(None, given.clone())).await, Some(leech(None, want)), "{given:?}");
    }
}

#[tokio::test]
async fn an_unknown_dump_with_none_configured_is_refused() {
    let h = Harness::new("").await;
    assert_eq!(resolved(&h, "", leech(named("nope"), None)).await, None);
    let sent = h.fake.take();
    let Some(Sent::Send { rendered, .. }) = sent.last() else { panic!("{sent:?}") };
    assert_eq!(rendered.text(), "There is no dump chat named nope. Add it in /usetting first.");
}

#[tokio::test]
async fn mirror_names_categories_and_user_tokens() {
    let id = "0AbCdEfGhIjKlMnOpQr";
    let config = format!(
        "GDRIVE_ID = \"{id}\"\nINDEX_URL = \"https://idx\"\nRCLONE_PATH = \"remote:base\"\nUPLOAD_PATHS = \"{{'films': 'remote:Films/'}}\""
    );
    let h = Harness::new(&config).await;
    let gdrive =
        |id: &str, index: Option<&str>| Destination::GDrive { id: Some(id.into()), index: index.map(Into::into) };
    let rclone = |path: &str| Destination::Rclone { path: Some(path.into()) };
    let cases = [
        ("", Destination::Named("films".into()), rclone("remote:Films")),
        ("", Destination::Named("nope".into()), Destination::Named("nope".into())),
        ("", Destination::Rclone { path: None }, rclone("remote:base")),
        ("", Destination::GDrive { id: None, index: None }, rclone("remote:base")),
        ("-up gd", Destination::GDrive { id: None, index: None }, gdrive(id, None)),
        ("-gc gd", Destination::GDrive { id: None, index: None }, gdrive(id, Some("https://idx"))),
        ("-gc 1x|https://i", Destination::GDrive { id: None, index: None }, gdrive("1x", Some("https://i"))),
        ("-yt -gc gd", Destination::YouTube, Destination::YouTube),
        ("-gc Default", Destination::Rclone { path: None }, gdrive(id, Some("https://idx"))),
        ("-gc Root", Destination::GDrive { id: None, index: None }, gdrive(id, Some("https://idx"))),
    ];
    for (args, given, want) in cases {
        assert_eq!(resolved(&h, args, given.clone()).await, Some(want), "{args} {given:?}");
    }
    let owner = h.actor(OWNER).await;
    h.ctx.core.set_user_setting(&owner, None, "USER_TOKENS", Some(OptionValue::Bool(true))).await.unwrap();
    set(&h, "DEFAULT_UPLOAD", "gd").await;
    let tokens = [
        (Destination::Named("films".into()), rclone("mrcc:remote:Films")),
        (Destination::GDrive { id: None, index: None }, gdrive(&format!("mtp:{id}"), None)),
        (Destination::GDrive { id: Some(format!("tp:{id}")), index: None }, gdrive(&format!("tp:{id}"), None)),
    ];
    for (given, want) in tokens {
        assert_eq!(resolved(&h, "", given.clone()).await, Some(want), "{given:?}");
    }
}
