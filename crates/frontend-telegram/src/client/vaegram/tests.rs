//! Tests of the VaeGram transport: rendered text is never parsed, errors map correctly, updates arrive and reloads
//! keep handlers.

use std::sync::Arc;
use std::time::Duration;

use rmlx_telegram::pool::{Connect, Pool, Spec};
use rmlx_types::ChatRef;
use tokio::sync::mpsc;
use vaegram::enums::{MessageEntityType as T, ParseMode};
use vaegram::test::{CallKind, TestBuilder, TestChat, TestMessage, TestUpdate, TestUser};
use vaegram::types::{InlineAction, ReplyMarkup};
use vaegram::{Client, Error, RpcError};

use super::{Bot, Telegram, listen};
use crate::client::transport::{Incoming, MessageRef, Transport, TransportError};
use crate::dispatch::callback::Data;
use crate::dispatch::handler::Sessions;
use crate::testing::Harness;
use crate::ui::render::{Button, Kind, Photo, Rendered};

const TOPIC: ChatRef = ChatRef { chat: -100_123, thread: Some(7) };

fn html() -> (Telegram, vaegram::test::CallRecorder) {
    let (client, recorder) = TestBuilder::new().parse_mode(ParseMode::Html).recording();
    (Telegram::new(client), recorder)
}

fn kind(kind: &Kind) -> T {
    match kind {
        Kind::Bold => T::Bold,
        Kind::Code => T::Code,
        Kind::Link(_) => T::TextLink,
        other => unreachable!("{other:?}"),
    }
}

#[tokio::test]
async fn text_entities_buttons_and_topic_match_the_rendered() {
    let (telegram, recorder) = html();
    let rendered = Rendered::new()
        .plain("<b>not bold</b> ")
        .bold(Rendered::new().plain("a ").code("b"))
        .plain(" ")
        .link("site", "https://example.com")
        .row([Button::callback("Go", Data::new("tasks", "open", "1").unwrap())])
        .row([Button::url("Web", "https://example.com")]);
    let sent = telegram.post(TOPIC, Some(9), &rendered, false).await.unwrap();
    assert_eq!(sent.text(), rendered.text());
    let entities: Vec<_> = sent.entities().unwrap_or_default().iter().map(|e| (e.kind, e.offset, e.length)).collect();
    let expected: Vec<_> =
        rendered.entities().iter().map(|e| (kind(&e.kind), e.offset as i32, e.length as i32)).collect();
    assert_eq!(entities, expected);
    assert_eq!(sent.entities().unwrap()[2].url.as_deref(), Some("https://example.com"));
    let Some(ReplyMarkup::Inline(keyboard)) = sent.reply_markup() else { panic!("no keyboard") };
    let buttons: Vec<_> = keyboard.rows.iter().map(|row| (&row[0].text, &row[0].action)).collect();
    assert_eq!(
        buttons,
        [
            (&"Go".to_owned(), &InlineAction::Callback("tasks:open:1".into())),
            (&"Web".to_owned(), &InlineAction::Url("https://example.com".into())),
        ]
    );
    assert_eq!((sent.message_thread_id, sent.reply_to_message_id), (Some(7), Some(9)));
    assert!(matches!(
        &recorder.calls()[..],
        [.., call] if matches!(&call.kind, CallKind::SendMessage { chat_id: -100_123, reply_to_message_id: Some(9), .. })
    ));
}

#[tokio::test]
async fn edits_answers_and_documents_are_never_parsed() {
    let (telegram, recorder) = html();
    let markup = Rendered::from("<b>x</b>");
    let at = telegram.send(TOPIC, None, &markup.clone().document("a.txt", b"hi".to_vec())).await.unwrap();
    telegram.edit(at, &markup).await.unwrap();
    telegram.answer(5, &markup, true).await.unwrap();
    let kinds: Vec<_> = recorder.take_calls().into_iter().map(|c| c.kind).collect();
    assert!(kinds.iter().any(|k| matches!(k, CallKind::SendMedia { caption, .. } if caption == "<b>x</b>")));
    assert!(kinds.iter().any(|k| matches!(k, CallKind::EditMessage { text: Some(t), .. } if t == "<b>x</b>")));
    assert!(kinds.iter().any(
            |k| matches!(k, CallKind::AnswerCallbackQuery { query_id: 5, text: Some(t), alert: true, .. } if t == "<b>x</b>")
        ));
}

#[tokio::test]
async fn an_edit_too_long_for_a_caption_is_sent_again_shortened() {
    let (client, script) = TestBuilder::new().scripted();
    script.auto_reply(true);
    let telegram = Telegram::new(client);
    let at = MessageRef { chat: TOPIC, id: 3 };
    let long = Rendered::new().bold("x".repeat(3000));
    let edits = |calls: Vec<vaegram::test::RecordedCall>| -> Vec<usize> {
        let texts = calls.into_iter().filter_map(|c| match c.kind {
            CallKind::EditMessage { text: Some(text), .. } => Some(text.chars().count()),
            _ => None,
        });
        texts.collect()
    };
    script.fail_next("messages.editMessage", Error::Rpc(RpcError::new(400, "MEDIA_CAPTION_TOO_LONG", None)));
    assert_eq!(telegram.edit(at, &long).await, Ok(()));
    assert_eq!(edits(script.take_calls()), [3000, 1024]);
    assert_eq!(telegram.edit(at, &long).await, Ok(()));
    assert_eq!(edits(script.take_calls()), [3000]);
}

#[tokio::test]
async fn telegram_errors_map_to_transport_errors() {
    let (client, script) = TestBuilder::new().scripted();
    script.auto_reply(true);
    let telegram = Telegram::new(client);
    let at = MessageRef { chat: TOPIC, id: 3 };
    let rpc = |code, name: &str, value| Error::Rpc(RpcError::new(code, name, value));
    script.fail_next("messages.editMessage", rpc(400, "MESSAGE_NOT_MODIFIED", None));
    assert_eq!(telegram.edit(at, &Rendered::from("same")).await, Ok(()));
    let to = ChatRef { chat: 77, thread: None };
    for (error, expected) in [
        (rpc(403, "USER_IS_BLOCKED", None), TransportError::Blocked),
        (rpc(400, "INPUT_USER_DEACTIVATED", None), TransportError::Deactivated),
        (rpc(400, "CHAT_WRITE_FORBIDDEN", None), TransportError::Gone),
        (rpc(400, "BUTTON_URL_INVALID", None), TransportError::BadButtons),
        (rpc(400, "REPLY_MARKUP_TOO_LONG", None), TransportError::BadButtons),
        (rpc(420, "FLOOD_WAIT", Some(30)), TransportError::Flood(Duration::from_secs(30))),
    ] {
        script.fail_next("messages.sendMessage", error);
        assert_eq!(telegram.send(to, None, &Rendered::from("x")).await, Err(expected));
    }
    script.fail_next("messages.sendMedia", rpc(400, "PHOTO_INVALID_DIMENSIONS", None));
    let banner = Rendered::from("x").photo(Photo::Url("https://a.b/c.jpg".into()));
    assert_eq!(telegram.send(to, None, &banner).await, Err(TransportError::BadPhoto));
    script.fail_next("messages.sendMessage", rpc(401, "AUTH_KEY_UNREGISTERED", None));
    assert!(matches!(telegram.send(to, None, &Rendered::from("x")).await, Err(TransportError::Failed(_))));
}

#[tokio::test]
async fn updates_arrive_as_incoming_with_edits_flagged() {
    let (client, recorder): (Client, _) = TestBuilder::new().recording();
    let (tx, mut rx) = mpsc::channel(8);
    listen(&client, &tx);
    let forum = TestChat::supergroup(-100_123).forum(true);
    let from = TestUser::new(5).first_name("Ann");
    recorder.feed(TestMessage::in_chat(forum.clone(), from.clone(), "/ping").id(3).thread_id(7)).await;
    recorder.feed(TestUpdate::EditedMessage(TestMessage::in_chat(forum, from, "/pong").id(3).thread_id(7))).await;
    let mut next = async || tokio::time::timeout(Duration::from_secs(5), rx.recv()).await.ok().flatten();
    let (Some(Incoming::Message(new)), Some(Incoming::Message(edit))) = (next().await, next().await) else {
        panic!("no messages")
    };
    assert_eq!((new.edited, edit.edited), (false, true));
    assert_eq!((edit.at, edit.text.as_str()), (MessageRef { chat: TOPIC, id: 3 }, "/pong"));
    assert_eq!(edit.sender.map(|u| (u.id, u.name)), Some((5, "Ann".into())));
    assert_eq!((new.reply, new.private), (None, false), "the topic's root is no reply");
}

#[derive(Debug, Default)]
struct Recorders(std::sync::Mutex<Vec<vaegram::test::CallRecorder>>);

#[async_trait::async_trait]
impl Connect for Recorders {
    async fn connect(&self, _: &Spec) -> Result<Client, Error> {
        let (client, recorder) = TestBuilder::new().recording();
        self.0.lock().unwrap().push(recorder);
        Ok(client)
    }
}

#[tokio::test]
async fn a_reload_keeps_the_bot_handlers_and_the_transport() {
    let h = Harness::new("BOT_TOKEN = \"1:abc\"\nTELEGRAM_API = 2040\nTELEGRAM_HASH = \"hash\"").await;
    let fake = Arc::new(Recorders::default());
    let pool = Pool::start(Arc::clone(&h.ctx.config) as _, Arc::clone(&fake) as _).await.unwrap();
    let (tx, mut rx) = mpsc::channel(8);
    let bot = Bot::new(Arc::new(pool), tx);
    bot.reload().await.unwrap();
    let recorder = fake.0.lock().unwrap()[1].clone();
    recorder.feed(TestMessage::private(9, "/start")).await;
    assert!(matches!(rx.try_recv(), Ok(Incoming::Message(m)) if m.text == "/start"));
    bot.transport().send(ChatRef { chat: 9, thread: None }, None, &"hi".into()).await.unwrap();
    assert_eq!(recorder.sent_texts(9), ["hi"]);
}
