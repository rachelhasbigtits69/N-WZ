//! VaeGram test pool for stream tests, with a channel message holding `movie.mkv`; `pool`, `host`, `Login`: the shared
//! fixtures.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

use async_trait::async_trait;
use futures_util::FutureExt;
use rmlx_telegram::pool::{Connect, Pool, Spec};
use rmlx_testkit::fixture_bytes;
use rmlx_tools::{Host, Registry, Supervisor};
use rmlx_types::{OptionValue, Settings};
use vaegram::Client;
use vaegram::raw::{Serializable, base, types};
use vaegram::test::{Reply, Script, TestBuilder, TestChat};

pub(super) const SIZE: usize = (1 << 20) + 100;
pub(super) const CHANNEL: i64 = -1_000_000_000_005;

pub(super) struct Login {
    pub(super) stream: usize,
    pub(super) helper: usize,
}

impl Settings for Login {
    fn get(&self, key: &str) -> Option<OptionValue> {
        let tokens =
            |n: usize| (n > 0).then(|| OptionValue::List((1..=n).map(|n| OptionValue::Str(n.to_string())).collect()));
        match key {
            "TELEGRAM_API" => Some(OptionValue::Int(1)),
            "TELEGRAM_HASH" | "BOT_TOKEN" => Some(OptionValue::Str("x".into())),
            "STREAM_TOKENS" => tokens(self.stream),
            "HELPER_TOKENS" => tokens(self.helper),
            _ => None,
        }
    }
}

#[derive(Debug, Default)]
struct Fake {
    scripts: Mutex<Vec<(String, Script)>>,
}

#[async_trait]
impl Connect for Fake {
    async fn connect(&self, spec: &Spec) -> Result<Client, vaegram::Error> {
        let (client, script) = TestBuilder::new().scripted();
        script.know_chat(TestChat::channel(5));
        script.on_call("channels.getMessages", |_| Reply::Raw(answer()));
        let data = fixture_bytes(SIZE);
        script.on_call("upload.getFile", move |call| {
            let (body, n) = (call.body(), call.body().len());
            let offset = i64::from_le_bytes(body[n - 12..n - 4].try_into().unwrap()) as usize;
            let limit = u32::from_le_bytes(body[n - 4..].try_into().unwrap()) as usize;
            let bytes = data[offset.min(SIZE)..(offset + limit).min(SIZE)].to_vec();
            let file = types::upload::File { r#type: base::storage::FileType::FilePartial, mtime: 0, bytes };
            Reply::Raw(base::upload::File::File(Box::new(file)).to_bytes())
        });
        self.scripts.lock().unwrap_or_else(PoisonError::into_inner).push((spec.setting.clone(), script));
        Ok(client)
    }
}

pub(super) fn pool(login: Login) -> (Arc<Pool>, Vec<(String, Script)>) {
    let fake = Arc::new(Fake::default());
    let pool = Pool::start(Arc::new(login), fake.clone()).now_or_never().unwrap().unwrap();
    let scripts = fake.scripts.lock().unwrap_or_else(PoisonError::into_inner).split_off(0);
    (Arc::new(pool), scripts)
}

pub(super) fn host_with(settings: Arc<dyn Settings>) -> Host {
    Host {
        tools: Arc::new(Registry::default()),
        data: ".".into(),
        settings,
        daemon: Arc::new(|spec| Arc::new(Supervisor::new(spec, ".".into(), ".".into(), Arc::new(Instant::now)))),
    }
}

pub(super) fn host() -> Host {
    host_with(Arc::new(NoSettings))
}

struct NoSettings;

impl Settings for NoSettings {
    fn get(&self, _: &str) -> Option<OptionValue> {
        None
    }
}

fn answer() -> Vec<u8> {
    let name = types::DocumentAttributeFilename { file_name: "movie.mkv".into() };
    let name = base::DocumentAttribute::DocumentAttributeFilename(Box::new(name));
    let document = types::Document::new(1, 1, vec![1], 0, "video/x-matroska".into(), SIZE as i64, 2, vec![name]);
    let document = Some(base::Document::Document(Box::new(document)));
    let media = types::MessageMediaDocument { document, ..types::MessageMediaDocument::new() };
    let mut message =
        types::Message::new(7, base::Peer::PeerChannel(types::PeerChannel { channel_id: 5 }), 0, String::new());
    message.media = Some(base::MessageMedia::MessageMediaDocument(Box::new(media)));
    let channel = types::Channel {
        broadcast: true,
        access_hash: Some(1),
        ..types::Channel::new(5, "Test chat".into(), base::ChatPhoto::ChatPhotoEmpty, 0)
    };
    let found = types::messages::ChannelMessages {
        messages: vec![base::Message::Message(Box::new(message))],
        chats: vec![base::Chat::Channel(Box::new(channel))],
        ..types::messages::ChannelMessages::new(7, 1, Vec::new(), Vec::new(), Vec::new(), Vec::new())
    };
    base::messages::Messages::ChannelMessages(Box::new(found)).to_bytes()
}
