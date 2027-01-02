//! Tests clone arguments, the chat security rule, share links, plain URLs and the range limit.

use rmlx_engine::args::{self, CLONE_FLAGS};
use rmlx_types::{ChatRef, CloneFilter, Destination, EngineHint, Origin, Role, Secret, Source, TaskSpec, TgTarget};

use super::spec;
use crate::client::transport::{Message, MessageRef, Sent};
use crate::dispatch::handler::{Call, HandlerError};
use crate::testing::{Harness, OWNER, user};
use crate::ui::usage::send_usage;

const CHAT: ChatRef = ChatRef { chat: -100, thread: Some(7) };

fn sent(from: i64, id: i64, text: &str) -> Message {
    Message { sender: Some(user(from)), ..Message::new(MessageRef { chat: CHAT, id }, text) }
}

async fn made(h: &Harness, from: i64, id: i64, text: &str, role: Option<Role>) -> Call {
    let actor = h.actor(from).await;
    let message = sent(from, id, text);
    Call { actor, role, message, name: "clone", args: String::new(), tr: h.ctx.tr(actor.user).await }
}

fn parsed(message: &Message) -> args::Args {
    let line = message.text.split('\n').next().unwrap_or_default();
    let rest = line.split_once(' ').map_or("", |(_, rest)| rest);
    args::parse_with(rest, CLONE_FLAGS)
}

async fn run(h: &Harness, call: &Call) -> Result<Option<TaskSpec>, HandlerError> {
    let args = parsed(&call.message);
    let mut mapped = args.task(false).unwrap();
    mapped.engine = EngineHint::Clone;
    spec(&h.ctx, call, &args, mapped).await
}

fn replied(sent: &[Sent]) -> &crate::ui::render::Rendered {
    match sent {
        [Sent::Send { rendered, .. }] => rendered,
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn the_argument_table_through_spec() {
    let h = Harness::new("").await;
    let call = made(&h, OWNER, 9, "/cl https://t.me/c/1/5-9 -ud 123 -fwd", Some(Role::Owner)).await;
    let task = run(&h, &call).await.unwrap().unwrap();
    assert_eq!(task.engine, EngineHint::Clone);
    assert_eq!(task.origin, Origin::Telegram { chat: CHAT, message: 9 });
    assert_eq!(
        task.source,
        Source::TgMessage { chat: ChatRef { chat: -1001, thread: None }, message: 5, last: Some(9) }
    );
    assert_eq!(
        task.dest,
        Destination::TgClone {
            chats: vec![TgTarget::Chat(ChatRef { chat: 123, thread: None })],
            filter: CloneFilter::default(),
            forward: true,
            pm: Some(OWNER),
        }
    );

    let call = made(&h, OWNER, 10, "/cl 1AbCdEfGhIjKlMnOpQrStUvWxYz012345 -up gd", None).await;
    let task = run(&h, &call).await.unwrap().unwrap();
    assert_eq!(task.source, Source::GDriveId("1AbCdEfGhIjKlMnOpQrStUvWxYz012345".into()));
    assert_eq!(task.dest, Destination::GDrive { id: None, index: None });

    let call = made(&h, OWNER, 11, "/cl remote:dir -sync", None).await;
    let task = run(&h, &call).await.unwrap().unwrap();
    assert_eq!(task.source, Source::RclonePath("remote:dir".into()));
    assert_eq!(task.dest, Destination::Rclone { path: None });
    assert!(task.opts.sync);

    let call = made(&h, OWNER, 12, "/cl", None).await;
    assert!(run(&h, &call).await.unwrap().is_none());
    let usage = h.fake.take();
    send_usage(&h.ctx, &call.message, &call.tr, "clone").await.unwrap();
    assert_eq!(replied(&usage).text(), replied(&h.fake.take()).text());
}

#[tokio::test]
async fn a_link_to_a_private_chat_names_its_message() {
    let h = Harness::new("").await;
    let owner = made(&h, OWNER, 10, "/cl https://t.me/c/5/1 -ud 123", Some(Role::Owner)).await;
    let task = run(&h, &owner).await.unwrap().unwrap();
    assert_eq!(task.source, Source::TgMessage { chat: ChatRef { chat: -1005, thread: None }, message: 1, last: None });
    assert_eq!(
        task.dest,
        Destination::TgClone {
            chats: vec![TgTarget::Chat(ChatRef { chat: 123, thread: None })],
            filter: CloneFilter::default(),
            forward: false,
            pm: Some(OWNER),
        }
    );
}

#[tokio::test]
async fn a_share_link_clones_and_a_plain_url_is_the_usage_page() {
    let h = Harness::new("").await;
    let call = made(&h, OWNER, 9, "/cl https://new.gdtot.dad/file/123 -up gd", None).await;
    let task = run(&h, &call).await.unwrap().unwrap();
    assert_eq!(task.source, Source::Url(Secret::new("https://new.gdtot.dad/file/123")));
    assert_eq!(task.dest, Destination::GDrive { id: None, index: None });

    let call = made(&h, OWNER, 10, "/cl https://example.com/x", None).await;
    assert!(run(&h, &call).await.unwrap().is_none());
    let usage = h.fake.take();
    send_usage(&h.ctx, &call.message, &call.tr, "clone").await.unwrap();
    assert_eq!(replied(&usage).text(), replied(&h.fake.take()).text());
}

#[tokio::test]
async fn a_range_over_the_limit_is_refused() {
    let h = Harness::new("").await;
    let call = made(&h, OWNER, 9, "/cl https://t.me/c/1/1-10001 -ud 123", Some(Role::Owner)).await;
    assert!(run(&h, &call).await.unwrap().is_none());
    assert_eq!(replied(&h.fake.take()).text(), "Messages in this link: 10001. You can copy up to 10000 at once.");
}
