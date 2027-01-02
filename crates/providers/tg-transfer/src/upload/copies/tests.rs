//! Tests of post-upload copies: ghost mode, BotPM, the `-up` chat and dump chats.

use std::sync::Arc;

use rmlx_telegram::lease::Loads;
use rmlx_testkit::Env;
use rmlx_types::{
    ChatRef, Destination, FileEntry, FileSet, OptionValue, Origin, StepId, TaskCtx, TaskOptions, TgTarget,
    Transmission, UploadJob, Uploader,
};

use crate::upload::Leech;
use crate::upload::send::Via;
use crate::upload::target::Settled;
use crate::upload::testing::{Call, FakeSender, Map};
use rmlx_telegram::room::Rights;

const ME: i64 = 9;
const GROUP: ChatRef = ChatRef { chat: -1_001_000_000_001, thread: Some(4) };

fn leech(sender: &Arc<FakeSender>) -> Leech {
    let settings = Arc::new(Map::default());
    Leech { sender: Some(Arc::clone(sender) as _), settings, loads: Loads::default(), settled: Settled::default() }
}

fn copies(calls: &[Call]) -> Vec<ChatRef> {
    calls.iter().filter_map(|c| if let Call::Copy { to, .. } = c { Some(*to) } else { None }).collect()
}

#[tokio::test]
async fn a_user_session_post_in_the_group_is_sent_again_by_the_bot() {
    let env = Env::start().await.unwrap();
    let sender = Arc::new(FakeSender { session: Some(1 << 30), ..FakeSender::default() });
    let dest = Destination::Telegram { chat: None, copy: None, pm: Some(ME) };
    let job = UploadJob {
        origin: Origin::Telegram { chat: GROUP, message: 3 },
        opts: TaskOptions { transmission: Some(Transmission::User), ..TaskOptions::default() },
        ..UploadJob::owner(FileSet::from(vec![env.file("a.bin", 8).unwrap()]), dest)
    };
    let uploaded = leech(&sender).upload(&job, &env.ctx()).await.unwrap();
    let calls = sender.calls();
    assert!(matches!(calls[0], Call::Send { id: 1, via: Via::User, .. }), "{calls:?}");
    assert_eq!(calls[1..], [Call::Copy { from: GROUP.chat, id: 1, to: GROUP, sent: 2 }, Call::Delete { ids: vec![1] }]);
    assert_eq!((uploaded.files[0].message, uploaded.files[0].link.as_deref()), (2, Some("https://t.me/c/1/2")));
}

#[tokio::test]
async fn bot_pm_the_up_chat_and_each_own_dump_get_one_copy_but_no_dump_when_ud_named_a_chat() {
    let env = Env::start().await.unwrap();
    let post = Rights { post: true, manage: false };
    let rights = vec![((Via::Bot, -100, Some(ME)), post), ((Via::Bot, -200, Some(ME)), post)];
    let up = ChatRef { chat: -100, thread: Some(7) };
    let user = Map(vec![
        ("BOT_PM", OptionValue::Bool(true)),
        ("LEECH_LOG_CHAT", OptionValue::Str("-1001".into())),
        ("LEECH_DUMP_CHATS", OptionValue::Str("{'a': '-100|7', 'b': -200, 'c': -300}".into())),
    ]);
    let ctx = TaskCtx { settings: Arc::new(user), ..env.ctx() };
    let pm = ChatRef { chat: ME, thread: None };
    let dump = ChatRef { chat: -200, thread: None };
    let named = TgTarget::Chat(ChatRef { chat: -1001, thread: None });
    for (chat, want) in [(None, vec![pm, up, dump]), (Some(named), vec![pm, up])] {
        let sender = Arc::new(FakeSender { rights: rights.clone(), ..FakeSender::default() });
        let dest = Destination::Telegram { chat, copy: Some(TgTarget::Chat(up)), pm: Some(ME) };
        let job = UploadJob::owner(FileSet::from(vec![env.file("a.bin", 8).unwrap()]), dest);
        leech(&sender).upload(&job, &ctx).await.unwrap();
        assert_eq!(copies(&sender.calls()), want, "-300 isn't the requester's to post in");
    }
}

#[tokio::test]
async fn the_bots_bot_pm_copies_and_sends_screenshots_even_when_the_user_turned_theirs_off() {
    let env = Env::start().await.unwrap();
    let sender = Arc::new(FakeSender::default());
    let dest = Destination::Telegram {
        chat: Some(TgTarget::Chat(ChatRef { chat: -1001, thread: None })),
        copy: None,
        pm: Some(ME),
    };
    let shot = FileEntry { origin_step: Some(StepId::Screenshots), ..env.file("a.png", 8).unwrap() };
    let job = UploadJob::owner(FileSet::from(vec![env.file("a.bin", 8).unwrap(), shot]), dest);
    let leech = Leech { settings: Arc::new(Map(vec![("BOT_PM", OptionValue::Bool(true))])), ..leech(&sender) };
    let ctx = TaskCtx { settings: Arc::new(Map(vec![("BOT_PM", OptionValue::Bool(false))])), ..env.ctx() };
    leech.upload(&job, &ctx).await.unwrap();
    let calls = sender.calls();
    assert_eq!(copies(&calls), [ChatRef { chat: ME, thread: None }], "as common.py:185 and the done text");
    let shots: Vec<i64> =
        calls.iter().filter_map(|c| if let Call::Photos { chat, .. } = c { Some(*chat) } else { None }).collect();
    assert_eq!(shots, [ME, -1001], "telegram_uploader.py:236: PM first, then the chat");
}
