//! Test pool of VaeGram clients where message 7 of a basic group holds a document served from fixture bytes. `pool`:
//! the bot alone; `broken`: the bot and one helper bot that finds the message but can't read its file; `source`,
//! `message`: the fixtures.

use std::sync::Arc;

use async_trait::async_trait;
use futures_util::FutureExt;
use rmlx_telegram::pool::{Connect, Pool, Spec};
use rmlx_testkit::fixture_bytes;
use rmlx_types::{ChatRef, OptionValue, Settings, Source};
use vaegram::Client;
use vaegram::raw::{Serializable, base, types};
use vaegram::test::{Reply, TestBuilder};

pub(super) const SIZE: usize = (1 << 20) + 100;

pub(super) fn source() -> Source {
    Source::TgMessage { chat: ChatRef { chat: -5, thread: None }, message: 7, last: None }
}

pub(super) fn pool() -> Arc<Pool> {
    start(false)
}

pub(super) fn broken() -> Arc<Pool> {
    start(true)
}

fn start(helper: bool) -> Arc<Pool> {
    Arc::new(Pool::start(Arc::new(Login { helper }), Arc::new(Fake)).now_or_never().unwrap().unwrap())
}

struct Login {
    helper: bool,
}

impl Settings for Login {
    fn get(&self, key: &str) -> Option<OptionValue> {
        match key {
            "TELEGRAM_API" => Some(OptionValue::Int(1)),
            "TELEGRAM_HASH" | "BOT_TOKEN" => Some(OptionValue::Str("x".into())),
            "HELPER_TOKENS" if self.helper => Some(OptionValue::List(vec![OptionValue::Str("1".into())])),
            _ => None,
        }
    }
}

#[derive(Debug)]
struct Fake;

#[async_trait]
impl Connect for Fake {
    async fn connect(&self, spec: &Spec) -> Result<Client, vaegram::Error> {
        let (client, script) = TestBuilder::new().scripted();
        script.auto_reply(true);
        script.on_call("messages.getMessages", |_| Reply::Raw(message()));
        let data = fixture_bytes(SIZE);
        let broken = spec.setting.starts_with("HELPER_TOKENS");
        script.on_call("upload.getFile", move |call| {
            if broken {
                return Reply::Error(vaegram::errors::RpcError::new(400, "LOCATION_INVALID", None).into());
            }
            let (body, n) = (call.body(), call.body().len());
            let offset = i64::from_le_bytes(body[n - 12..n - 4].try_into().unwrap()) as usize;
            let limit = u32::from_le_bytes(body[n - 4..].try_into().unwrap()) as usize;
            let bytes = data[offset.min(SIZE)..(offset + limit).min(SIZE)].to_vec();
            let file = types::upload::File { r#type: base::storage::FileType::FilePartial, mtime: 0, bytes };
            Reply::Raw(base::upload::File::File(Box::new(file)).to_bytes())
        });
        Ok(client)
    }
}

fn message() -> Vec<u8> {
    let name = types::DocumentAttributeFilename { file_name: "movie.mkv".into() };
    let name = base::DocumentAttribute::DocumentAttributeFilename(Box::new(name));
    let document = types::Document::new(1, 1, vec![1], 0, "video/x-matroska".into(), SIZE as i64, 2, vec![name]);
    let document = Some(base::Document::Document(Box::new(document)));
    let media = types::MessageMediaDocument { document, ..types::MessageMediaDocument::new() };
    let mut message = types::Message::new(7, base::Peer::PeerChat(types::PeerChat { chat_id: 5 }), 0, String::new());
    message.media = Some(base::MessageMedia::MessageMediaDocument(Box::new(media)));
    let messages = vec![base::Message::Message(Box::new(message))];
    let found = types::messages::Messages { messages, topics: Vec::new(), chats: Vec::new(), users: Vec::new() };
    base::messages::Messages::Messages(Box::new(found)).to_bytes()
}
