//! Tests `/usetting`: every page and its words, toggles, thumbnail upload, Reset all, host selection, the AI page and
//! secret masking.

use rmlx_types::pages::USER_PAGES;
use rmlx_types::{Kind, OptionValue, StoredFile, settings};

use super::{View, files, userset_press, usetting};
use crate::client::transport::{Document, Message, MessageRef, Sent};
use crate::testing::{CHAT, Harness, OWNER, call, flat, press, run, sent, user};
use crate::ui::render::Rendered;

pub(super) async fn open(h: &Harness, from: i64) -> MessageRef {
    usetting(h.ctx.clone(), call(h, from, "usetting", "").await).await.unwrap();
    *sent(&h.fake.take()[0]).0
}

pub(super) async fn shows(h: &Harness, from: i64, at: MessageRef, data: &str) -> (String, Vec<String>) {
    run(&h.ctx, userset_press, press(h, from, at, data).await.unwrap()).await;
    let done = h.fake.take();
    let (_, shown) = sent(done.iter().rfind(|s| matches!(s, Sent::Edit { .. })).unwrap());
    (flat(&shown.text()), shown.keyboard().iter().flatten().map(|b| b.text.clone()).collect())
}

#[tokio::test]
async fn todays_tasks_show_only_to_those_whose_tasks_are_counted() {
    for (config, theirs, owners) in
        [("", "Tasks Today 0", None), ("DAILY_TASK_LIMIT = 5", "Today 0 of 5", Some("Today No limit"))]
    {
        let h = Harness::new(config).await;
        let owner = h.actor(OWNER).await;
        h.ctx.core.authorize_user(&owner, None, h.actor(7).await.user).await.unwrap();
        for (from, want) in [(7, Some(theirs)), (OWNER, owners)] {
            let menu = open(&h, from).await;
            let (text, _) = shows(&h, from, menu, "userset:page:main").await;
            assert!(want.map_or(!text.contains("Today"), |want| text.contains(want)), "{text}");
        }
    }
}

#[tokio::test]
async fn an_own_off_beats_the_bots_on_and_a_key_never_set_shows_the_bots() {
    let h = Harness::new("MEDIA_GROUP = true\nLEECH_PREFIX = \"@bot\"").await;
    let me = h.actor(OWNER).await;
    h.ctx.core.set_user_setting(&me, None, "MEDIA_GROUP", Some(OptionValue::Bool(false))).await.unwrap();
    let menu = open(&h, OWNER).await;
    let (text, buttons) = shows(&h, OWNER, menu, "userset:page:leech").await;
    assert!(text.contains("Media Group ⬠ Off"), "{text}");
    assert!(buttons.contains(&"⬠ Media Group".to_owned()), "{buttons:?}");
    assert!(text.contains("Prefix @bot"), "{text}");
    let (text, buttons) = shows(&h, OWNER, menu, "userset:menu:LEECH_PREFIX").await;
    assert!(text.contains("Now @bot · the bot's default"), "{text}");
    assert!(!buttons.contains(&"Reset".to_owned()), "{buttons:?}");
}

#[tokio::test]
async fn a_bots_value_that_is_not_shown_is_named_as_its_default() {
    let h = Harness::new("INDEX_URL = \"https://idx\"\nMETADATA = \"title=x\"").await;
    let me = h.actor(OWNER).await;
    let menu = open(&h, OWNER).await;
    let (text, _) = shows(&h, OWNER, menu, "userset:page:gdrive").await;
    assert!(text.contains("Index URL the bot's default") && !text.contains("https://idx"), "{text}");
    let (text, _) = shows(&h, OWNER, menu, "userset:menu:METADATA").await;
    assert!(text.contains("Now the bot's default") && !text.contains("title=x"), "{text}");
    h.ctx.core.set_user_setting(&me, None, "GDRIVE_ID", Some(OptionValue::Str("0Bxx".into()))).await.unwrap();
    let (text, _) = shows(&h, OWNER, menu, "userset:page:gdrive").await;
    assert!(text.contains("Index URL None"), "the bot's index isn't for an own folder: {text}");
}

#[tokio::test]
async fn the_bots_own_remote_is_only_named_as_set() {
    let h = Harness::new("RCLONE_PATH = \"botremote:secret\"").await;
    let menu = open(&h, OWNER).await;
    let (text, _) = shows(&h, OWNER, menu, "userset:menu:RCLONE_PATH").await;
    assert!(text.contains("Now Saved · the bot's default") && !text.contains("botremote"), "{text}");
}

#[tokio::test]
async fn a_jpeg_document_is_stored_a_png_needs_ffmpeg_and_remove_drops_it() {
    let h = Harness::new("").await;
    let menu = open(&h, OWNER).await;
    let me = h.actor(OWNER).await;
    let tr = h.ctx.tr(me.user).await;
    let v = View { ctx: &h.ctx, tr: &tr, actor: me, chat: CHAT, user: user(OWNER) };
    let sent_file = |id, bytes: &[u8]| {
        let mut m = Message::new(MessageRef { chat: CHAT, id }, "");
        m.sender = Some(user(OWNER));
        m.document = Some(Document { name: Some("thumb".into()), mime: None, size: bytes.len() as u64, duration: 0 });
        h.fake.add_file(m.at, bytes.to_vec());
        m
    };
    let thumb = || h.ctx.core.user_file(&me, Some(CHAT), StoredFile::Thumbnail);

    let png = files::store(&v, "THUMBNAIL", &sent_file(60, b"\x89PNG\r\n\x1a\n")).await.unwrap_err();
    assert_eq!(png.text(), "Send the thumbnail as a photo, or as an image file such as a JPEG, PNG or WebP.");
    assert_eq!(thumb().await.unwrap(), None);
    files::store(&v, "THUMBNAIL", &sent_file(61, &[0xFF, 0xD8, 0xFF, 0xE0, 0, 16])).await.unwrap();
    assert!(thumb().await.unwrap().is_some());

    let (text, _) = shows(&h, OWNER, menu, "userset:remove:THUMBNAIL").await;
    assert!(text.contains("Now None"), "{text}");
    assert_eq!(thumb().await.unwrap(), None);
}

#[tokio::test]
async fn reset_all_drops_own_settings_and_files_and_then_hides_itself() {
    let h = Harness::new("").await;
    let me = h.actor(OWNER).await;
    let core = &h.ctx.core;
    core.put_user_file(&me, None, StoredFile::RcloneConf, Some(b"[gd]\ntype = drive\ntoken = {}\n")).await.unwrap();
    core.set_user_setting(&me, None, "LEECH_PREFIX", Some(OptionValue::Str("@me".into()))).await.unwrap();
    let menu = open(&h, OWNER).await;

    let (_, buttons) = shows(&h, OWNER, menu, "userset:page:main").await;
    assert!(buttons.contains(&"Reset All".to_owned()), "{buttons:?}");
    let (text, buttons) = shows(&h, OWNER, menu, "userset:ask_reset").await;
    assert!(text.starts_with("⧉ Reset all settings "), "{text}");
    assert_eq!(buttons, ["Yes, Reset", "Keep Them", "← Back", "✕ Close"]);
    let (_, buttons) = shows(&h, OWNER, menu, "userset:reset_all:yes").await;
    assert!(!buttons.contains(&"Reset All".to_owned()), "{buttons:?}");
    assert_eq!(core.user_file(&me, None, StoredFile::RcloneConf).await.unwrap(), None);
    let prefix = core.user_settings(&me, None).await.unwrap().into_iter().find(|v| v.key == "LEECH_PREFIX").unwrap();
    assert!(!prefix.own, "{prefix:?}");
}

#[tokio::test]
async fn hosts_toggle_on_and_off_and_the_last_one_stays() {
    let h = Harness::new("").await;
    let menu = open(&h, OWNER).await;
    let (text, buttons) = shows(&h, OWNER, menu, "userset:page:uphoster").await;
    assert!(text.contains("Upload To Gofile"), "{text}");
    assert!(buttons.contains(&"Upload To".to_owned()), "{buttons:?}");

    let (text, buttons) = shows(&h, OWNER, menu, "userset:uph:pixeldrain").await;
    assert!(text.starts_with("⧉ Uphoster ⟩ Upload To"), "{text}");
    assert_eq!(&buttons[..5], ["⬟ Gofile", "⬠ BuzzHeavier", "⬟ PixelDrain", "⬠ DevUploads", "⬠ VikingFile"]);
    let (text, _) = shows(&h, OWNER, menu, "userset:page:uphoster").await;
    assert!(text.contains("Upload To Gofile, PixelDrain"), "{text}");

    shows(&h, OWNER, menu, "userset:uph:gofile").await;
    run(&h.ctx, userset_press, press(&h, OWNER, menu, "userset:uph:pixeldrain").await.unwrap()).await;
    let alert = h.fake.take().into_iter().find_map(|s| match s {
        Sent::Answer { rendered, alert: true, .. } => Some(rendered.text()),
        _ => None,
    });
    assert_eq!(alert.as_deref(), Some("Keep at least one host on."));
    let (text, _) = shows(&h, OWNER, menu, "userset:page:uphoster").await;
    assert!(text.contains("Upload To PixelDrain"), "{text}");
}

#[tokio::test]
async fn dash_s_sets_a_key_from_the_users_own_message_only() {
    let h = Harness::new("").await;
    let me = h.actor(OWNER).await;
    for (sender, stored) in [(OWNER + 1, None), (OWNER, Some(OptionValue::Str("new".into())))] {
        let mut set = call(&h, OWNER, "usetting", "-s lprefix").await;
        let mut value = Message::new(MessageRef { chat: CHAT, id: 3 }, "new");
        value.sender = Some(user(sender));
        set.message.reply = Some(Box::new(value));
        usetting(h.ctx.clone(), set).await.unwrap();
        let own = h.ctx.core.user_settings(&me, Some(CHAT)).await.unwrap();
        assert_eq!(own.into_iter().find(|v| v.key == "LEECH_PREFIX").filter(|v| v.own).and_then(|v| v.value), stored);
    }
}

#[tokio::test]
async fn the_ai_page_is_linked_only_when_the_bot_has_an_assistant() {
    let linked = async |h: &Harness| {
        let menu = open(h, OWNER).await;
        shows(h, OWNER, menu, "userset:page:main").await.1.contains(&"AI Settings".to_owned())
    };
    let without = Harness::new("").await;
    assert!(!linked(&without).await);

    let with = Harness::new("").await.with_assistant(std::sync::Arc::new(rmlx_testkit::FakeAssistant::default()));
    assert!(linked(&with).await);
}

#[tokio::test]
async fn an_ai_key_is_refused_without_master_key_and_shows_masked_with_it() {
    const KEY: &str = "sk-ant-api03-fake-abcd";
    let assistant = || std::sync::Arc::new(rmlx_testkit::FakeAssistant::default());
    let h = Harness::new("").await.with_assistant(assistant());
    let me = h.actor(OWNER).await;
    let tr = h.ctx.tr(me.user).await;
    let v = View { ctx: &h.ctx, tr: &tr, actor: me, chat: CHAT, user: user(OWNER) };
    let refused = super::edit::set(&v, "AI_API_KEY", KEY).await.unwrap_err();
    assert!(refused.text().contains("set MASTER_KEY first"), "{}", refused.text());

    let h = Harness::new(&format!("MASTER_KEY = \"{}\"", "ab".repeat(32))).await.with_assistant(assistant());
    let me = h.actor(OWNER).await;
    let tr = h.ctx.tr(me.user).await;
    let v = View { ctx: &h.ctx, tr: &tr, actor: me, chat: CHAT, user: user(OWNER) };
    super::edit::set(&v, "AI_API_KEY", KEY).await.unwrap();
    let menu = open(&h, OWNER).await;
    for data in ["userset:page:ai", "userset:menu:AI_API_KEY"] {
        let (text, buttons) = shows(&h, OWNER, menu, data).await;
        assert!(!text.contains(KEY) && !buttons.iter().any(|b| b.contains(KEY)), "{data}: {text} {buttons:?}");
        assert!(text.contains("***abcd"), "{data}: {text}");
    }
}

async fn direct(h: &Harness, args: &str, reply: Option<Message>) -> (String, Vec<Sent>) {
    let mut set = call(h, OWNER, "usetting", args).await;
    set.message.reply = reply.map(Box::new);
    usetting(h.ctx.clone(), set).await.unwrap();
    let done = h.fake.take();
    (sent(done.iter().find(|s| matches!(s, Sent::Send { .. })).unwrap()).1.text(), done)
}

async fn direct_help(h: &Harness) -> Rendered {
    let me = h.actor(OWNER).await;
    let tr = h.ctx.tr(me.user).await;
    super::direct_help(&View { ctx: &h.ctx, tr: &tr, actor: me, chat: CHAT, user: user(OWNER) })
}

fn switch(key: &str) -> bool {
    matches!(key, "DEFAULT_UPLOAD" | "UPHOSTER_SERVICE")
        || settings().iter().any(|spec| spec.key == key && spec.kind == Kind::Bool)
}

async fn page(h: &Harness, menu: MessageRef, data: &str) -> Rendered {
    run(&h.ctx, userset_press, press(h, OWNER, menu, data).await.unwrap()).await;
    let done = h.fake.take();
    let shown = sent(done.iter().rfind(|s| matches!(s, Sent::Edit { .. })).unwrap()).1.clone();
    let length = shown.text().encode_utf16().count();
    assert!(length < 3000, "{data}: {length}");
    shown
}

#[tokio::test]
async fn every_page_and_key_has_its_words_and_a_few_look_as_drawn() {
    let config = format!(
        "MASTER_KEY = \"{}\"\nDRIVE_CATEGORY_MODE = true\nSAVE_MSG = true\nSHOW_MEDIAINFO = true\n\
         DAILY_TASK_LIMIT = 5\nDISABLE_SEEDR = false",
        "ab".repeat(32)
    );
    let h = Harness::new(&config).await.with_assistant(std::sync::Arc::new(rmlx_testkit::FakeAssistant::default()));
    let me = h.actor(OWNER).await;
    for (key, value) in [
        ("LEECH_CAPTION", "<b>{filename}</b>"),
        ("FFMPEG_CMDS", "{'mp3': ['-i mltb.audio mltb.mp3'], 'srt': ['-i mltb.mkv mltb.srt']}"),
        ("LEECH_DUMP_CHATS", "{'Movies': -1001234567890, 'Shows': '-1001234567891|12'}"),
        ("GDRIVE_ID", "0Bxx"),
        ("DRIVE_CAT", "TV|1Ayy|https://index.tv"),
    ] {
        h.ctx.core.set_user_setting(&me, None, key, Some(OptionValue::Str(value.into()))).await.unwrap();
    }
    for key in ["AS_DOCUMENT", "BOT_PM"] {
        h.ctx.core.set_user_setting(&me, None, key, Some(OptionValue::Bool(true))).await.unwrap();
    }
    let menu = open(&h, OWNER).await;
    for (name, data) in [
        ("uset_main", "userset:page:main"),
        ("uset_leech", "userset:page:leech"),
        ("uset_cloud", "userset:page:mirror"),
        ("uset_drive", "userset:page:gdrive"),
        ("uset_video", "userset:page:ffset"),
        ("uset_general", "userset:page:general"),
        ("uset_hosts", "userset:uph:none"),
        ("uset_split", "userset:menu:LEECH_SPLIT_SIZE"),
        ("uset_caption", "userset:menu:LEECH_CAPTION"),
        ("uset_ffmpeg", "userset:menu:FFMPEG_CMDS"),
        ("uset_dumps", "userset:menu:LEECH_DUMP_CHATS"),
        ("uset_session", "userset:menu:USER_SESSION"),
        ("uset_reset", "userset:ask_reset"),
        ("uset_unknown", "userset:page:nope"),
    ] {
        insta::assert_snapshot!(name, page(&h, menu, data).await);
    }
    for known in USER_PAGES {
        let data = format!("userset:page:{}", known.id);
        let shown = page(&h, menu, &data).await.to_string();
        assert!(!shown.contains("tg_uset."), "{data}: {shown}");
        for key in known.keys.iter().filter(|key| !switch(key)) {
            let shown = page(&h, menu, &format!("userset:menu:{key}")).await.to_string();
            assert!(!shown.contains("tg_uset."), "{key}: {shown}");
        }
    }
}

fn from(sender: i64, text: &str) -> Message {
    let mut message = Message::new(MessageRef { chat: CHAT, id: 3 }, text);
    message.sender = Some(user(sender));
    message
}

#[tokio::test]
async fn dash_s_takes_wzmlxs_flags_and_says_what_is_missing() {
    let h = Harness::new("CMD_SUFFIX = \"1\"").await;
    let help = direct(&h, "-s", None).await.0;
    insta::assert_snapshot!("usetting_direct_help", direct_help(&h).await);
    assert!(help.starts_with("⧉ Quick set\n"), "{help}");
    for args in ["-s nope", "-x"] {
        assert_eq!(direct(&h, args, None).await.0, help, "{args}");
    }
    let file = |mime: &str| {
        let mut message = from(OWNER, "");
        message.document = Some(Document { name: None, mime: Some(mime.into()), size: 9, duration: 0 });
        message
    };
    for (args, reply, said) in [
        ("-s cap", None, "⧉ Reply to a message"),
        ("-s cap", Some(from(7, "x")), "⧉ Not your message"),
        ("-s cap", Some(file("image/png")), "⧉ No text there"),
        ("-s thumb", Some(from(OWNER, "x")), "⧉ No picture there"),
        ("-s thumb", Some(file("video/mp4")), "⧉ No picture there"),
    ] {
        let answer = direct(&h, args, reply).await.0;
        assert_eq!(answer.lines().next(), Some(said), "{args}: {answer}");
    }
    for (args, name) in [("-set PREFIX", "LEECH_PREFIX"), ("-s suffix", "LEECH_SUFFIX"), ("-s cap", "LEECH_CAPTION")] {
        let (said, _) = direct(&h, args, Some(from(OWNER, "new"))).await;
        assert!(said.contains(name) && said.contains("new"), "{args}: {said}");
    }
}

#[tokio::test]
async fn dash_s_thumb_keeps_the_users_photo() {
    let h = Harness::new("").await;
    let mut photo = from(OWNER, "");
    photo.document = Some(Document { name: None, mime: Some("image/jpeg".into()), size: 6, duration: 0 });
    h.fake.add_file(photo.at, vec![0xFF, 0xD8, 0xFF, 0xE0, 0, 16]);
    let (said, done) = direct(&h, "-s thumb", Some(photo)).await;
    assert!(flat(&said).contains("Now Saved"), "{said}");
    assert!(!done.iter().any(|s| matches!(s, Sent::Delete(_))), "{done:?}");
}

#[tokio::test]
async fn export_and_import_are_on_the_first_page() {
    let h = Harness::new("").await;
    let menu = open(&h, OWNER).await;
    let both = |buttons: &[String]| ["Export", "Import"].map(|b| buttons.iter().any(|x| x == b));
    assert_eq!(both(&shows(&h, OWNER, menu, "userset:page:main").await.1), [true, true]);
}
