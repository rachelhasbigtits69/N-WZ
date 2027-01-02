//! Tests of upload target checks: posting rights whatever the role, owner chats, unstarted PMs and a user session that
//! can't delete.

use std::sync::Arc;

use rmlx_telegram::lease::Loads;
use rmlx_telegram::pool::{PREMIUM_SPLIT, SPLIT};
use rmlx_types::{
    ChatRef, Destination, FileSet, NoFiles, OptionValue, Origin, Role, TaskError, TgTarget, Transmission, UploadJob,
    Uploader,
};

use super::Settled;
use crate::upload::Leech;
use crate::upload::send::Via;
use crate::upload::testing::{FakeSender, Map};
use rmlx_telegram::room::Rights;

const ME: i64 = 7;

fn leech(sender: FakeSender, bot: Map) -> Leech {
    let settings = Arc::new(bot);
    Leech { sender: Some(Arc::new(sender)), settings, loads: Loads::default(), settled: Settled::default() }
}

fn job(chat: Option<i64>, role: Role) -> UploadJob {
    let chat = chat.map(|chat| TgTarget::Chat(ChatRef { chat, thread: None }));
    let dest = Destination::Telegram { chat, copy: None, pm: Some(ME) };
    let origin = Origin::Telegram { chat: ChatRef { chat: -1_001_000_000_001, thread: None }, message: 3 };
    UploadJob { role, origin, ..UploadJob::owner(FileSet::default(), dest) }
}

fn refused(result: Result<(), TaskError>) -> (String, Vec<(String, String)>) {
    match result {
        Err(TaskError::Failed { key, args, .. }) => (key, args),
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn a_chat_the_requester_cant_post_in_is_refused_whatever_their_role() {
    for role in [Role::User, Role::Sudo, Role::Owner] {
        let uploader = leech(FakeSender::default(), Map::default());
        let (key, args) = refused(uploader.preflight(&job(Some(-1001), role), &NoFiles).await);
        assert_eq!((key.as_str(), args), ("ul_dump.not_member", vec![("chat".into(), "-1001".into())]), "{role:?}");
    }
    let member = FakeSender {
        rights: vec![((Via::Bot, -1001, Some(ME)), Rights { post: true, manage: false })],
        ..FakeSender::default()
    };
    assert!(leech(member, Map::default()).preflight(&job(Some(-1001), Role::User), &NoFiles).await.is_ok());
}

#[tokio::test]
async fn the_owners_chats_pass_and_an_unstarted_pm_is_refused() {
    let log = Map(vec![("LEECH_LOG_CHAT", OptionValue::Str("-1002|4".into()))]);
    assert!(leech(FakeSender::default(), log).preflight(&job(None, Role::User), &NoFiles).await.is_ok());
    let dumps = Map(vec![("LEECH_DUMP_CHATS", OptionValue::Str("{'films': '-1003'}".into()))]);
    assert!(leech(FakeSender::default(), dumps).preflight(&job(Some(-1003), Role::User), &NoFiles).await.is_ok());

    let unstarted = FakeSender { unstarted: vec![ME], ..FakeSender::default() };
    let (key, _) = refused(leech(unstarted, Map::default()).preflight(&job(Some(ME), Role::User), &NoFiles).await);
    assert_eq!(key, "ul_dump.start_bot");
    let hidden = FakeSender { hidden: vec![(Via::Bot, -1003)], ..FakeSender::default() };
    let dumps = Map(vec![("LEECH_DUMP_CHATS", OptionValue::Str("{'films': -1003}".into()))]);
    let (key, _) = refused(leech(hidden, dumps).preflight(&job(Some(-1003), Role::User), &NoFiles).await);
    assert_eq!(key, "ul_dump.not_found");
}

#[tokio::test]
async fn a_user_session_that_cant_delete_leaves_the_upload_to_the_bot() {
    let log = || Map(vec![("LEECH_LOG_CHAT", OptionValue::Str("-1002".into()))]);
    let job = UploadJob {
        opts: rmlx_types::TaskOptions { transmission: Some(Transmission::User), ..Default::default() },
        ..job(None, Role::User)
    };
    let weak = Rights { post: true, manage: false };
    let sender = FakeSender {
        session: Some(PREMIUM_SPLIT),
        rights: vec![((Via::User, -1002, None), weak)],
        ..FakeSender::default()
    };
    let uploader = leech(sender, log());
    uploader.preflight(&job, &NoFiles).await.unwrap();
    assert_eq!(uploader.part_limit(&job), SPLIT);
    let sender = uploader.sender.as_deref().unwrap();
    let target = super::resolve(sender, &job, &log()).await.unwrap();
    assert_eq!((target.chat.chat, target.mode), (-1002, Transmission::Bot));

    let able = leech(FakeSender { session: Some(PREMIUM_SPLIT), ..FakeSender::default() }, log());
    able.preflight(&job, &NoFiles).await.unwrap();
    assert_eq!(able.part_limit(&job), PREMIUM_SPLIT);
}
