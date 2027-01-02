//! Test harness: a `Ctx` over a temporary store, fake transport and fixed clock. `Harness`: `new` and `with_*`
//! constructors, `actor`; `Hold`: provider holding tasks, steered by `magnet:` sources; `FakeFeeds`, `FakeSessions`;
//! `call`, `press`, `run`, `submit`: helpers.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use async_trait::async_trait;
use rmlx_engine::access::auth::Auth;
use rmlx_engine::access::gates::Gates;
use rmlx_engine::clock::FixedClock;
use rmlx_engine::config::i18n::I18n;
use rmlx_engine::config::settings::Config;
use rmlx_engine::core::{Core, Parts};
use rmlx_engine::registry::Registry;
use rmlx_engine::runtime::events::Events;
use rmlx_engine::runtime::pipeline::{NoAdvisor, Pipeline};
use rmlx_engine::stats::Sampler;
use rmlx_types::{
    Accept, Account, Actor, Answer, ChatRef, Destination, DownloadJob, Downloaded, Downloader, EngineHint, FileEntry,
    FileKind, FileSet, Origin, Prompt, Provider, Remote, Search, SeedrLinks, Settings, Source, State, Surface, TaskCtx,
    TaskError, TaskId, TaskOptions, TaskSpec, Updater, UploadJob, Uploaded, Uploader, settings,
};
use tempfile::TempDir;

use crate::client::transport::{Callback, FakeTransport, Me, Message, MessageRef, Sent, TransportError, User};
use crate::dispatch::callback::Menus;
use crate::dispatch::handler::{Call, Ctx, Handled, Press, Sessions, Stop, Waiters};
use crate::ui::render::Rendered;

mod scenario;
mod surface;

pub const OWNER: i64 = 101;
pub const BOT: i64 = 42;

pub const TEST_TIME: Duration = std::time::Duration::from_secs(1_700_000_000);

pub fn sample() -> rmlx_engine::stats::Sample {
    use rmlx_engine::stats::{Proc, Sample};
    const GIB: u64 = 1 << 30;
    Sample {
        cpu: 12.5,
        ram_used: 3 * GIB,
        ram_total: 8 * GIB,
        swap_used: 0,
        swap_total: 2 * GIB,
        rss: 24 << 20,
        peak_rss: 32 << 20,
        disk_free: 120 * GIB,
        disk_total: 256 * GIB,
        disk_io: Some((40 * GIB, 25 * GIB)),
        net_received: 5 * GIB,
        net_sent: GIB,
        packets_received: 4_567_890,
        packets_sent: 1_234_567,
        cpus: rmlx_engine::stats::Cpus {
            logical: 8,
            physical: Some(4),
            instance: 4,
            usable: 8,
            mhz: 2_400,
            load: Some([0.5, 1.0, 2.25]),
        },
        system_uptime: std::time::Duration::from_secs(3 * 86_400 + 3_600),
        uptime: std::time::Duration::from_secs(5_400),
        top: vec![
            Proc { pid: 4242, name: "rmlx".into(), cpu: 8.5, mem: 0.3 },
            Proc { pid: 77, name: "aria2c".into(), cpu: 2.0, mem: 1.5 },
        ],
    }
}

#[derive(Debug, Default)]
pub struct FakeFeeds(std::sync::Mutex<HashMap<String, String>>);

impl FakeFeeds {
    pub fn set(&self, url: &str, body: &str) {
        self.0.lock().unwrap().insert(url.to_owned(), body.to_owned());
    }
}

#[async_trait]
impl rmlx_engine::core::rss::fetch::Fetch for FakeFeeds {
    async fn get(
        &self,
        url: &str,
        _: rmlx_types::Role,
        _: bool,
    ) -> Result<String, rmlx_engine::core::rss::fetch::FetchError> {
        self.0.lock().unwrap().get(url).cloned().ok_or(rmlx_engine::core::rss::fetch::FetchError::Status(404))
    }
}

#[derive(Debug, Default)]
pub struct FakeSessions(pub std::sync::atomic::AtomicUsize);

#[async_trait]
impl Sessions for FakeSessions {
    async fn reload(&self) -> Result<(), TransportError> {
        self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok(())
    }

    fn counts(&self) -> Option<(usize, usize)> {
        Some((3, 1))
    }
}

#[derive(Debug)]
pub struct Harness {
    pub ctx: Arc<Ctx>,
    pub fake: Arc<FakeTransport>,
    pub clock: Arc<FixedClock>,
    pub sessions: Arc<FakeSessions>,
    _dir: TempDir,
}

impl Harness {
    pub async fn new(config: &str) -> Self {
        Self::with_providers(config, Registry::new([]), Registry::new([])).await
    }

    pub async fn with_providers(
        config: &str,
        downloaders: Registry<dyn Downloader>,
        uploaders: Registry<dyn Uploader>,
    ) -> Self {
        Self::build(config, downloaders, uploaders, Registry::new([]), None, None, Registry::new([]), None, None).await
    }

    pub async fn with_remotes(config: &str, remotes: Registry<dyn Remote>) -> Self {
        Self::build(config, Registry::new([]), Registry::new([]), remotes, None, None, Registry::new([]), None, None)
            .await
    }

    pub async fn with_plugins(config: &str, plugins: Arc<dyn rmlx_types::Plugins>) -> Self {
        Self::build(
            config,
            Registry::new([]),
            Registry::new([]),
            Registry::new([]),
            Some(plugins),
            None,
            Registry::new([]),
            None,
            None,
        )
        .await
    }

    pub async fn with_feeds(config: &str, feeds: Arc<FakeFeeds>) -> Self {
        Self::build(
            config,
            Registry::new([]),
            Registry::new([]),
            Registry::new([]),
            None,
            Some(feeds),
            Registry::new([]),
            None,
            None,
        )
        .await
    }

    pub async fn with_search(config: &str, search: Registry<dyn Search>) -> Self {
        Self::build(config, Registry::new([]), Registry::new([]), Registry::new([]), None, None, search, None, None)
            .await
    }

    pub async fn with_seedr(config: &str, accounts: Registry<dyn Account>, links: Arc<dyn SeedrLinks>) -> Self {
        Self::build(
            config,
            Registry::new([]),
            Registry::new([]),
            Registry::new([]),
            None,
            None,
            Registry::new([]),
            Some((accounts, links)),
            None,
        )
        .await
    }

    pub async fn with_updater(config: &str, updater: Arc<dyn Updater>) -> Self {
        Self::build(
            config,
            Registry::new([]),
            Registry::new([]),
            Registry::new([]),
            None,
            None,
            Registry::new([]),
            None,
            Some(updater),
        )
        .await
    }

    #[allow(clippy::too_many_arguments, reason = "one slot per provider registry a test can swap")]
    async fn build(
        config: &str,
        downloaders: Registry<dyn Downloader>,
        uploaders: Registry<dyn Uploader>,
        remotes: Registry<dyn Remote>,
        plugins: Option<Arc<dyn rmlx_types::Plugins>>,
        feeds: Option<Arc<FakeFeeds>>,
        search: Registry<dyn Search>,
        seedr: Option<(Registry<dyn Account>, Arc<dyn SeedrLinks>)>,
        updater: Option<Arc<dyn Updater>>,
    ) -> Self {
        let (accounts, seedr_links) = match seedr {
            Some((accounts, links)) => (accounts, Some(links)),
            None => (Registry::new([]), None),
        };
        let dir = tempfile::tempdir().unwrap();
        let store = rmlx_store::open(dir.path(), None, "rmlx").await.unwrap();
        let env = HashMap::from([("OWNER_ID".to_owned(), OWNER.to_string())]);
        let config = Arc::new(Config::load(Arc::clone(&store), settings(), config, &env).await.unwrap());
        let clock = Arc::new(FixedClock::new(SystemTime::UNIX_EPOCH + TEST_TIME));
        let core = Core::new(Parts {
            store: Arc::clone(&store),
            auth: Auth::new(Arc::clone(&store), Arc::clone(&config) as Arc<dyn Settings>, Arc::clone(&clock) as _),
            config: Arc::clone(&config),
            gates: Gates::new(vec![]),
            resolvers: rmlx_engine::registry::Registry::new([]),
            downloaders,
            uploaders,
            cloners: rmlx_engine::registry::Registry::new([]),
            search,
            remotes,
            accounts,
            seedr_links,
            pipeline: Pipeline::new(vec![], Arc::new(NoAdvisor)),
            media: rmlx_engine::core::Media::default(),
            events: Arc::new(Events::new(256)),
            prompt_timeout: Duration::from_secs(60),
            downloads: dir.path().join("downloads"),
            clock: Arc::clone(&clock) as _,
        })
        .unwrap();
        let core = match plugins {
            Some(plugins) => core.with_plugins(plugins),
            None => core,
        };
        let core = match feeds {
            Some(feeds) => core.with_rss_fetch(feeds),
            None => core,
        };
        let core = match updater {
            Some(updater) => core.with_updater(updater),
            None => core,
        };
        let fake = Arc::new(FakeTransport::new(Me { id: BOT, username: Some("rmlx_bot".into()), premium: false }));
        let sessions = Arc::new(FakeSessions::default());
        let ctx = Arc::new(Ctx {
            plugins: Vec::new(),
            core: Arc::new(core),
            transport: Arc::clone(&fake) as _,
            config,
            i18n: Arc::new(I18n::embedded().unwrap()),
            clock: Arc::clone(&clock) as _,
            stats: Arc::new(Sampler::fixed(sample())),
            menus: Menus::new(1000),
            waiters: Waiters::default(),
            sessions: Arc::clone(&sessions) as _,
            stop: Stop::default(),
            multi: std::sync::Mutex::default(),
            names: std::sync::Mutex::default(),
            live: crate::ui::live::Live::default(),
            data: dir.path().join("data"),
            tokens: Arc::default(),
            logins: crate::guard::tokens::Lockout::default(),
            rss: crate::commands::rss::Posted::default(),
            assistant: None,
            why: crate::ui::done::Whys::default(),
        });
        Self { ctx, fake, clock, sessions, _dir: dir }
    }

    #[must_use]
    pub fn with_assistant(mut self, assistant: Arc<dyn rmlx_types::Assistant>) -> Self {
        if let Some(ctx) = Arc::get_mut(&mut self.ctx) {
            ctx.assistant = Some(crate::commands::ai::Ai(assistant));
        }
        self
    }

    pub async fn actor(&self, telegram: i64) -> Actor {
        Actor { user: self.ctx.core.identify(telegram).await.unwrap(), surface: Surface::Telegram }
    }
}

pub(crate) const CHAT: ChatRef = ChatRef { chat: -100, thread: Some(7) };

pub(crate) fn flat(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub(crate) fn user(id: i64) -> User {
    User { id, name: format!("u{id}"), username: None, ..User::default() }
}

pub(crate) async fn call(h: &Harness, from: i64, name: &'static str, args: &str) -> Call {
    let actor = h.actor(from).await;
    let mut message = Message::new(MessageRef { chat: CHAT, id: 5 }, format!("/{name} {args}"));
    message.sender = Some(user(from));
    h.fake.add_message(message.clone());
    Call { actor, role: None, message, name, args: args.into(), tr: h.ctx.tr(actor.user).await }
}

pub(crate) async fn press(
    h: &Harness,
    from: i64,
    at: MessageRef,
    data: &str,
) -> Result<Press, crate::dispatch::callback::CallbackError> {
    let actor = h.actor(from).await;
    let data = h.ctx.menus.press(at.chat.chat, at.id, actor.user, data, h.ctx.clock.now())?;
    let callback = Callback { id: 9, from: user(from), message: at, data: data.to_string() };
    Ok(Press { actor, role: None, callback, data, tr: h.ctx.tr(actor.user).await })
}

pub(crate) fn sent(rendered: &Sent) -> (&MessageRef, &Rendered) {
    match rendered {
        Sent::Send { at, rendered, .. } | Sent::Edit { message: at, rendered } => (at, rendered),
        other => panic!("{other:?}"),
    }
}

pub(crate) async fn run(ctx: &Arc<Ctx>, f: fn(Arc<Ctx>, Press) -> Handled, press: Press) {
    f(Arc::clone(ctx), press).await.unwrap();
}

#[derive(Debug)]
pub struct Hold;

impl Provider for Hold {
    fn id(&self) -> &str {
        "hold"
    }
}

#[async_trait]
impl Downloader for Hold {
    fn accepts(&self, _: &Source, _: &EngineHint) -> Accept {
        Accept::Yes(1)
    }

    async fn download(&self, job: &DownloadJob, ctx: &TaskCtx) -> Result<Downloaded, TaskError> {
        let source = &job.source;
        if let Source::Magnet(magnet) = source
            && ["magnet:done", "magnet:finish"].contains(&magnet.as_str())
        {
            let name = format!("{}.bin", magnet.trim_start_matches("magnet:"));
            let failed = |e: std::io::Error| TaskError::failed("prompt.timeout", e.to_string());
            tokio::fs::create_dir_all(&ctx.folder).await.map_err(failed)?;
            tokio::fs::write(ctx.folder.join(&name), b"x").await.map_err(failed)?;
            return Ok(FileSet::from(vec![FileEntry::new(name, 1, FileKind::Other)]).into());
        }
        if *source == Source::Magnet("magnet:fail".into()) {
            return Err(TaskError::failed("prompt.timeout", "a test failure"));
        }
        if *source == Source::Magnet("magnet:ask".into()) {
            let prompt = Prompt::choose("tg_status.prompt.yes", vec!["a".into(), "b".into()]);
            if let Ok(Answer::Chosen(n)) = ctx.ask(prompt).await {
                ctx.progress.update_detail(|d| d.sub_name = format!("chose {n}"));
            }
        }
        ctx.cancel.cancelled().await;
        Err(TaskError::Cancelled)
    }
}

#[async_trait]
impl Uploader for Hold {
    fn accepts(&self, _: &Destination) -> Accept {
        Accept::Yes(1)
    }

    async fn upload(&self, job: &UploadJob, ctx: &TaskCtx) -> Result<Uploaded, TaskError> {
        if job.files.files.iter().any(|f| f.path.ends_with("finish.bin")) {
            return Ok(Uploaded::default());
        }
        ctx.cancel.cancelled().await;
        Err(TaskError::Cancelled)
    }
}

pub async fn harness(config: &str) -> Harness {
    let (mut downloaders, mut uploaders) = (Registry::new([]), Registry::new([]));
    downloaders.register(Arc::new(Hold) as Arc<dyn Downloader>);
    uploaders.register(Arc::new(Hold) as Arc<dyn Uploader>);
    Harness::with_providers(config, downloaders, uploaders).await
}

pub async fn submit(h: &Harness, owner: Actor, chat: ChatRef, message: i64, source: &str) -> TaskId {
    let id = submit_queued(h, owner, chat, message, source).await;
    while h.ctx.core.task(id).is_some_and(|t| t.state == State::QueuedDownload) {
        tokio::task::yield_now().await;
    }
    id
}

pub async fn submit_queued(h: &Harness, owner: Actor, chat: ChatRef, message: i64, source: &str) -> TaskId {
    let spec = TaskSpec {
        owner: owner.user,
        origin: Origin::Telegram { chat, message },
        source: Source::Magnet(source.into()),
        engine: EngineHint::Auto,
        opts: TaskOptions { name: Some(format!("task-{message}.bin")), ..TaskOptions::default() },
        dest: Destination::leech(),
    };
    h.ctx.core.submit(&owner, Some(chat), spec).await.unwrap()
}
