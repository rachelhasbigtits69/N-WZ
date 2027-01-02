//! Telegram frontend crate root: transport, router, parser, menus and status. `Parts`: what is shared with the core;
//! `Frontend`: `connect` or `new` before the core, since its `gate` goes into it; `run`: routes updates and live
//! messages until stopped.

pub mod client;
pub(crate) mod commands;
pub mod dispatch;
pub(crate) mod guard;
mod settings;
#[cfg(test)]
mod testing;
pub(crate) mod ui;

use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;

use rmlx_engine::access::auth::Auth;
use rmlx_engine::access::gates::GateHook;
use rmlx_engine::clock::Clock;
use rmlx_engine::config::i18n::I18n;
use rmlx_engine::config::settings::Config;
use rmlx_engine::core::Core;
use rmlx_engine::stats::Sampler;
use rmlx_store::StoredTask;
use rmlx_telegram::pool::Pool;
use rmlx_types::{Command as Plugin, Role};
use thiserror::Error;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use tracing::warn;

use crate::client::transport::{Incoming, Transport};
use crate::client::vaegram::Bot;
use crate::commands::system::{migrated, restart};
use crate::dispatch::callback::Menus;
use crate::dispatch::handler::{Ctx, Sessions, Stop, Waiters};
use crate::dispatch::router::Router;
use crate::guard::gates::TelegramGate;
use crate::guard::tokens::{Lockout, Tokens};
use crate::ui::{crash, done, live, prompt, started, unfinished};

const UPDATES: usize = 256;
const MENUS: usize = 1000;

#[derive(Debug)]
pub struct Parts {
    pub config: Arc<Config>,
    pub auth: Auth,
    pub i18n: Arc<I18n>,
    pub clock: Arc<dyn Clock>,
    pub data: PathBuf,
    pub unfinished: Vec<StoredTask>,
}

#[derive(Debug, Error)]
pub enum StartError {
    #[error("the shorteners' HTTP client: {0}")]
    Http(#[from] rmlx_net::Error),
}

pub struct Frontend {
    parts: Parts,
    transport: Arc<dyn Transport>,
    sessions: Arc<dyn Sessions>,
    bot: Option<Arc<Bot>>,
    updates: mpsc::Receiver<Incoming>,
    gate: Arc<TelegramGate>,
    tokens: Arc<Tokens>,
    stop: Stop,
    assistant: Option<commands::ai::Ai>,
}

impl fmt::Debug for Frontend {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Frontend").field("bot", &self.bot).finish_non_exhaustive()
    }
}

impl Frontend {
    pub fn connect(parts: Parts, pool: Arc<Pool>) -> Result<Self, StartError> {
        let (tx, updates) = mpsc::channel(UPDATES);
        let bot = Arc::new(Bot::new(pool, tx));
        let mut frontend = Self::new(parts, bot.transport(), Arc::clone(&bot) as _, updates)?;
        frontend.bot = Some(bot);
        Ok(frontend)
    }

    pub fn new(
        parts: Parts,
        transport: Arc<dyn Transport>,
        sessions: Arc<dyn Sessions>,
        updates: mpsc::Receiver<Incoming>,
    ) -> Result<Self, StartError> {
        let tokens = Arc::new(Tokens::default());
        let http = rmlx_net::Client::guarded(Role::User, false)?;
        let gate = Arc::new(TelegramGate::new(
            parts.auth.clone(),
            Arc::clone(&transport),
            Arc::clone(&parts.config),
            Arc::clone(&parts.i18n),
            Arc::clone(&parts.clock),
            Arc::clone(&tokens),
            http,
        ));
        Ok(Self {
            parts,
            transport,
            sessions,
            bot: None,
            updates,
            gate,
            tokens,
            stop: Stop::default(),
            assistant: None,
        })
    }

    #[must_use]
    pub fn with_assistant(mut self, assistant: Arc<dyn rmlx_types::Assistant>) -> Self {
        self.assistant = Some(commands::ai::Ai(assistant));
        self
    }

    #[must_use]
    pub fn gate(&self) -> Arc<dyn GateHook> {
        Arc::clone(&self.gate) as _
    }

    #[must_use]
    pub fn stop(&self) -> Stop {
        self.stop.clone()
    }

    pub async fn run(
        self,
        core: Arc<Core>,
        stats: Arc<Sampler>,
        plugins: Vec<Arc<dyn Plugin>>,
        stop: &CancellationToken,
    ) {
        let Self { parts, transport, sessions, bot, mut updates, gate, tokens, stop: asked, assistant } = self;
        if let Err(error) = gate.load_shorteners(&core).await {
            warn!(%error, "shortener.txt wasn't read");
        }
        let (live_events, prompt_events, done_events) = (core.events(), core.events(), core.events());
        let (started_events, rss_events) = (core.events(), core.events());
        let mut router = Router::new();
        for plugin in plugins {
            if let Err(error) = router.add_plugin(plugin) {
                warn!(%error, "a plugin command was left out");
            }
        }
        let router = Arc::new(router);
        let ctx = Arc::new(Ctx {
            plugins: router.plugins(),
            core,
            transport,
            config: parts.config,
            i18n: parts.i18n,
            clock: parts.clock,
            stats,
            menus: Menus::new(MENUS),
            waiters: Waiters::default(),
            sessions,
            stop: asked,
            multi: std::sync::Mutex::default(),
            names: std::sync::Mutex::default(),
            live: live::Live::default(),
            data: parts.data,
            tokens,
            logins: Lockout::default(),
            rss: crate::commands::rss::Posted::default(),
            assistant,
            why: ui::done::Whys::default(),
        });
        let restarted = restart::notify_restarted(&ctx).await.unwrap_or_else(|error| {
            warn!(%error, "the restart notice wasn't edited");
            None
        });
        if let Err(error) = migrated::notify_migrated(&ctx).await {
            warn!(%error, "the WZML-X import report wasn't sent");
        }
        let route = async {
            while let Some(Some(incoming)) = stop.run_until_cancelled(updates.recv()).await {
                router.handle(&ctx, incoming).await;
            }
        };
        let connected = async {
            if let Some(bot) = &bot {
                bot.run(stop).await;
            }
        };
        tokio::join!(
            route,
            ctx.live.run(&ctx, live_events, stop),
            prompt::run(&ctx, prompt_events, stop),
            Box::pin(done::run(&ctx, done_events, stop)),
            started::run(&ctx, started_events, stop),
            Box::pin(crate::commands::rss::run(&ctx, &router, rss_events, stop)),
            stop.run_until_cancelled(Box::pin(unfinished::run(&ctx, parts.unfinished, restarted))),
            ui::commands::run(&ctx, stop),
            crash::run(&ctx, stop),
            connected
        );
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::Arc;
    use std::time::{Duration, SystemTime};

    use rmlx_engine::access::auth::Auth;
    use rmlx_engine::access::gates::Gates;
    use rmlx_engine::clock::FixedClock;
    use rmlx_engine::config::i18n::I18n;
    use rmlx_engine::config::settings::Config;
    use rmlx_engine::core::Core;
    use rmlx_engine::registry::Registry;
    use rmlx_engine::runtime::events::Events;
    use rmlx_engine::runtime::pipeline::{NoAdvisor, Pipeline};
    use rmlx_engine::stats::Sampler;
    use rmlx_types::{
        Actor, ChatRef, Destination, Downloader, EngineHint, Origin, Settings, Source, Surface, TaskOptions, TaskSpec,
        Uploader, settings,
    };
    use tokio::sync::mpsc;
    use tokio_util::sync::CancellationToken;

    use super::{Frontend, Parts};
    use crate::client::transport::{FakeTransport, Incoming, Me, Message, MessageRef, Sent, User};
    use crate::testing::Hold;
    use crate::testing::{BOT, FakeSessions, OWNER, sample};

    const CHAT: ChatRef = ChatRef { chat: -100, thread: Some(4) };

    async fn wait_for(fake: &FakeTransport, wanted: impl Fn(&Sent) -> bool) {
        let mut seen = Vec::new();
        let found = async {
            while !seen.iter().any(&wanted) {
                tokio::time::sleep(Duration::from_millis(10)).await;
                seen.extend(fake.take());
            }
        };
        tokio::time::timeout(Duration::from_secs(5), found).await.unwrap_or_else(|_| panic!("{seen:#?}"));
    }

    #[tokio::test]
    async fn run_edits_the_restart_notice_routes_updates_opens_the_status_and_ends_at_stop() {
        let dir = tempfile::tempdir().unwrap();
        let store = rmlx_store::open(dir.path(), None, "rmlx").await.unwrap();
        let env = HashMap::from([("OWNER_ID".to_owned(), OWNER.to_string())]);
        let config = Arc::new(Config::load(Arc::clone(&store), settings(), "", &env).await.unwrap());
        let clock = Arc::new(FixedClock::new(SystemTime::UNIX_EPOCH + crate::testing::TEST_TIME));
        let auth = Auth::new(Arc::clone(&store), Arc::clone(&config) as Arc<dyn Settings>, Arc::clone(&clock) as _);
        let data = dir.path().join("data");
        std::fs::create_dir_all(&data).unwrap();
        let record = r#"{"chat":{"chat":-100,"thread":4},"message":9,"chats":[]}"#;
        std::fs::write(data.join("restart.json"), record).unwrap();
        let fake = Arc::new(FakeTransport::new(Me { id: BOT, username: Some("rmlx_bot".into()), premium: false }));
        let (updates, rx) = mpsc::channel(8);
        let i18n = Arc::new(I18n::embedded().unwrap());
        let parts = Parts {
            config: Arc::clone(&config),
            auth: auth.clone(),
            i18n,
            clock: Arc::clone(&clock) as _,
            data,
            unfinished: Vec::new(),
        };
        let frontend = Frontend::new(parts, Arc::clone(&fake) as _, Arc::new(FakeSessions::default()), rx).unwrap();
        let (mut downloaders, mut uploaders) = (Registry::new([]), Registry::new([]));
        downloaders.register(Arc::new(Hold) as Arc<dyn Downloader>);
        uploaders.register(Arc::new(Hold) as Arc<dyn Uploader>);
        let core = Arc::new(
            Core::new(rmlx_engine::core::Parts {
                store,
                auth,
                config,
                gates: Gates::new(vec![frontend.gate()]),
                resolvers: rmlx_engine::registry::Registry::new([]),
                downloaders,
                uploaders,
                cloners: rmlx_engine::registry::Registry::new([]),
                search: rmlx_engine::registry::Registry::new([]),
                remotes: rmlx_engine::registry::Registry::new([]),
                accounts: rmlx_engine::registry::Registry::new([]),
                seedr_links: None,
                pipeline: Pipeline::new(vec![], Arc::new(NoAdvisor)),
                media: rmlx_engine::core::Media::default(),
                events: Arc::new(Events::new(256)),
                prompt_timeout: Duration::from_secs(60),
                downloads: dir.path().join("downloads"),
                clock: clock as _,
            })
            .unwrap(),
        );
        let stop = CancellationToken::new();
        let running = tokio::spawn({
            let (core, stop) = (Arc::clone(&core), stop.clone());
            async move { frontend.run(core, Arc::new(Sampler::fixed(sample())), vec![], &stop).await }
        });

        wait_for(&fake, |s| matches!(s, Sent::Edit { message, .. } if *message == MessageRef { chat: CHAT, id: 9 }))
            .await;
        let mut ping = Message::new(MessageRef { chat: CHAT, id: 5 }, "/ping");
        ping.sender = Some(User { id: OWNER, name: "Owner".into(), username: None, ..User::default() });
        updates.send(Incoming::Message(ping)).await.unwrap();
        wait_for(&fake, |s| matches!(s, Sent::Send { reply_to: Some(5), .. })).await;

        let owner = Actor { user: core.identify(OWNER).await.unwrap(), surface: Surface::Telegram };
        let spec = TaskSpec {
            owner: owner.user,
            origin: Origin::Telegram { chat: CHAT, message: 6 },
            source: Source::Magnet("magnet:hold".into()),
            engine: EngineHint::Auto,
            opts: TaskOptions::default(),
            dest: Destination::leech(),
        };
        core.submit(&owner, Some(CHAT), spec).await.unwrap();
        wait_for(&fake, |s| matches!(s, Sent::Send { reply_to: Some(6), .. })).await;

        stop.cancel();
        tokio::time::timeout(Duration::from_secs(5), running).await.unwrap().unwrap();
    }
}
