//! End-to-end tests that uploaded and search plugins work through the bot across restarts.

use std::collections::HashMap;
use std::io::{Cursor, Write};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use rmlx_engine::access::auth::Auth;
use rmlx_engine::access::gates::Gates;
use rmlx_engine::clock::SystemClock;
use rmlx_engine::config::i18n::I18n;
use rmlx_engine::config::settings::Config;
use rmlx_engine::core::{Core, Media, Parts};
use rmlx_engine::registry::Registry;
use rmlx_engine::runtime::events::Events;
use rmlx_engine::runtime::pipeline::{NoAdvisor, Pipeline};
use rmlx_engine::stats::{Sample, Sampler};
use rmlx_frontend_telegram::Frontend;
use rmlx_frontend_telegram::client::transport::{
    Callback, Document, FakeTransport, Incoming, Me, Message, MessageRef, Sent, TransportError, User,
};
use rmlx_frontend_telegram::dispatch::handler::Sessions;
use rmlx_store::Store;
use rmlx_tools::{Host, Registry as Tools, Spec, Supervisor};
use rmlx_types::{ChatRef, Role, Settings, settings};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

const OWNER: i64 = 101;
const CHAT: ChatRef = ChatRef { chat: OWNER, thread: None };
const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../plugin-host/tests/fixtures");

mod refusal;

#[derive(Debug)]
struct NoSessions;

#[async_trait]
impl Sessions for NoSessions {
    async fn reload(&self) -> Result<(), TransportError> {
        Ok(())
    }
}

fn fixture_zip(name: &str) -> Vec<u8> {
    let fixtures = Path::new(FIXTURES);
    let wasm = std::fs::read(rmlx_plugin_template::build(&fixtures.join("Cargo.toml"), name).unwrap()).unwrap();
    let toml = std::fs::read(fixtures.join(name).join("plugin.toml")).unwrap();
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (entry, body) in [(format!("{name}/plugin.toml"), toml), (format!("{name}/plugin.wasm"), wasm)] {
        zip.start_file(entry, SimpleFileOptions::default()).unwrap();
        zip.write_all(&body).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn host(config: &Arc<Config>, data: &Path) -> Host {
    let clock = Arc::new(Instant::now);
    Host {
        tools: Arc::new(Tools::default()),
        data: data.to_owned(),
        settings: Arc::clone(config) as Arc<dyn Settings>,
        daemon: Arc::new(move |spec: Spec| {
            Arc::new(Supervisor::new(spec, "run".into(), "downloads".into(), clock.clone()))
        }),
    }
}

struct Bot {
    fake: Arc<FakeTransport>,
    updates: mpsc::Sender<Incoming>,
    stop: CancellationToken,
    running: tokio::task::JoinHandle<()>,
}

impl Bot {
    async fn start(store: &Arc<dyn Store>, data: &Path) -> Self {
        let env = HashMap::from([("OWNER_ID".to_owned(), OWNER.to_string())]);
        let config = Arc::new(Config::load(Arc::clone(store), settings(), "", &env).await.unwrap());
        let host = host(&config, data);
        let client = rmlx_net::Client::guarded(Role::User, false).unwrap();
        let plugins = super::start(&host, Arc::clone(store), client, None, &[]).await.unwrap();
        let auth = Auth::new(Arc::clone(store), Arc::clone(&config) as Arc<dyn Settings>, Arc::new(SystemClock));
        let fake = Arc::new(FakeTransport::new(Me { id: 1, username: Some("rmlx_bot".into()), premium: false }));
        let (updates, rx) = mpsc::channel(8);
        let parts = rmlx_frontend_telegram::Parts {
            config: Arc::clone(&config),
            auth: auth.clone(),
            i18n: Arc::new(I18n::embedded().unwrap()),
            clock: Arc::new(SystemClock),
            data: data.to_owned(),
            unfinished: Vec::new(),
        };
        let frontend = Frontend::new(parts, Arc::clone(&fake) as _, Arc::new(NoSessions), rx).unwrap();
        let core = Core::new(Parts {
            store: Arc::clone(store),
            auth,
            config,
            gates: Gates::new(vec![frontend.gate()]),
            resolvers: Registry::new([]),
            downloaders: Registry::new([]),
            uploaders: Registry::new([]),
            cloners: Registry::new([]),
            search: Registry::new([]),
            remotes: Registry::new([]),
            accounts: Registry::new([]),
            seedr_links: None,
            pipeline: Pipeline::new(vec![], Arc::new(NoAdvisor)),
            media: Media::default(),
            events: Arc::new(Events::new(64)),
            prompt_timeout: Duration::from_secs(60),
            downloads: data.join("downloads"),
            clock: Arc::new(SystemClock),
        })
        .unwrap()
        .with_plugins(plugins.host.unwrap());
        let stop = CancellationToken::new();
        let (core, commands, until) = (Arc::new(core), plugins.commands, stop.clone());
        let sampler = Arc::new(Sampler::fixed(Sample::default()));
        let running = tokio::spawn(async move { frontend.run(core, sampler, commands, &until).await });
        Self { fake, updates, stop, running }
    }

    async fn send(&self, id: i64, text: &str, document: Option<Vec<u8>>) {
        let mut message = Message::new(MessageRef { chat: CHAT, id }, text);
        message.sender = Some(User { id: OWNER, name: "Owner".into(), username: None, ..User::default() });
        if let Some(bytes) = document {
            let size = bytes.len() as u64;
            message.document = Some(Document { name: Some("echo.zip".into()), mime: None, size, duration: 0 });
            self.fake.add_file(message.at, bytes);
        }
        self.updates.send(Incoming::Message(message)).await.unwrap();
    }

    async fn press(&self, at: MessageRef, data: &str) {
        let from = User { id: OWNER, name: "Owner".into(), username: None, ..User::default() };
        let callback = Callback { id: at.id, from, message: at, data: data.into() };
        self.updates.send(Incoming::Callback(callback)).await.unwrap();
    }

    async fn shows(&self, wanted: &str) -> MessageRef {
        let mut seen = Vec::new();
        let found = async {
            loop {
                for sent in self.fake.take() {
                    match &sent {
                        Sent::Send { at, rendered, .. } | Sent::Edit { message: at, rendered }
                            if rendered.text().split_whitespace().collect::<Vec<_>>().join(" ").contains(wanted) =>
                        {
                            return *at;
                        }
                        _ => seen.push(sent),
                    }
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(60), found).await.unwrap_or_else(|_| panic!("{seen:#?}"))
    }

    async fn restart(self) {
        self.stop.cancel();
        self.running.await.unwrap();
    }
}

#[tokio::test]
async fn an_uploaded_plugin_approved_runs_its_command_after_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let store = rmlx_store::open(dir.path(), None, "rmlx").await.unwrap();
    let bot = Bot::start(&store, dir.path()).await;
    bot.send(1, "/plugins", None).await;
    let menu = bot.shows("Installed").await;
    bot.press(menu, "plugins:upload").await;
    bot.shows("Send a plugin file").await;
    bot.send(2, "", Some(fixture_zip("echo"))).await;
    bot.shows("⧉ echo ⟩").await;
    bot.press(menu, "plugins:approve:echo").await;
    bot.shows("State ⬟ On").await;
    bot.restart().await;

    let bot = Bot::start(&store, dir.path()).await;
    bot.send(3, "/echo hi", None).await;
    bot.shows("echo: hi").await;
    bot.restart().await;
}

#[tokio::test]
async fn an_enabled_search_plugin_joins_the_search_registry() {
    let dir = tempfile::tempdir().unwrap();
    let store = rmlx_store::open(dir.path(), None, "rmlx").await.unwrap();
    let bot = Bot::start(&store, dir.path()).await;
    bot.send(1, "/plugins", None).await;
    let menu = bot.shows("Installed").await;
    bot.press(menu, "plugins:upload").await;
    bot.shows("Send a plugin file").await;
    bot.send(2, "", Some(fixture_zip("search"))).await;
    bot.shows("⧉ search ⟩").await;
    bot.press(menu, "plugins:approve:search").await;
    bot.shows("State ⬟ On").await;
    bot.restart().await;

    let env = HashMap::from([("OWNER_ID".to_owned(), OWNER.to_string())]);
    let config = Arc::new(Config::load(Arc::clone(&store), settings(), "", &env).await.unwrap());
    let host = host(&config, dir.path());
    let client = rmlx_net::Client::guarded(Role::User, false).unwrap();
    let plugins = super::start(&host, Arc::clone(&store), client, None, &[]).await.unwrap();
    let built = crate::providers::build(&host, None, &std::collections::HashSet::new(), plugins.providers);
    assert!(built.search.ids().any(|id| id == "search"), "{:?}", built.search.ids().collect::<Vec<_>>());
}
