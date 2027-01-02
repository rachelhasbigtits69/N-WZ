//! The core's one door: every operation is checked against the caller's role. `Core::new`, `Parts`: assembly; `allow`,
//! `allow_ops`, `allow_role`: door checks for frontends and plugins; `identify`, `events`: contacts and event stream;
//! `run_ticks`, `stop_tasks`: ticking and shutdown. One global lock guards every `User` and `Chat` read-modify-write.

use std::collections::{HashMap, VecDeque};
use std::fmt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rmlx_store::{Store, StoredTask};
use rmlx_types::{
    Account, Actor, ChatRef, Cloner, Downloader, Event, Executor, OpSpec, Plugins, Prober, Remote, Resolver, Role,
    Search, SeedrLinks, Settings, TaskError, Thumbnailer, UpdateError, Updater, Uploader, UserId, operations,
};
use thiserror::Error;
use tokio::sync::broadcast;
use tokio_util::sync::CancellationToken;

use self::tasks::merge::Merges;
use self::tasks::table::{Table, Tasks};
use self::web::Logins;
use crate::access::audit::Audit;
use crate::access::auth::{Auth, AuthError};
use crate::access::daily::Daily;
use crate::access::gates::{Gates, Refusal};
use crate::access::secret::NoRandom;
use crate::clock::Clock;
use crate::config::base::Tunnel;
use crate::config::settings::{Config, ConfigError};
use crate::registry::{Registry, RegistryError};
use crate::runtime::events::Events;
use crate::runtime::lifecycle::record;
use crate::runtime::pipeline::{Host, LocalExecutor, Pipeline};
use crate::runtime::prompts::{AnswerError, Prompts};
use crate::runtime::queue::Queue;
use crate::vault::Vault;

mod audit;
mod category;
mod images;
mod mega;
pub mod ops;
mod plugins;
pub mod portal;
pub mod prompts;
mod remote;
pub mod rss;
mod search;
mod seedr;
mod select;
pub mod settings;
pub mod streams;
pub mod tasks;
mod update;
pub mod users;
mod vault;
pub mod web;

#[derive(Debug, Error)]
pub enum CoreError {
    #[error(transparent)]
    Auth(#[from] AuthError),
    #[error(transparent)]
    Random(#[from] NoRandom),
    #[error("refused: {}", .0.key)]
    Refused(Refusal),
    #[error(transparent)]
    Registry(#[from] RegistryError),
    #[error(transparent)]
    Config(#[from] ConfigError),
    #[error(transparent)]
    Answer(#[from] AnswerError),
    #[error("no such task")]
    NoTask,
    #[error("the bot is shutting down")]
    Closing,
    #[error("operation `{0}` isn't declared")]
    UnknownOp(&'static str),
    #[error(transparent)]
    Upload(TaskError),
    #[error("plugins aren't built in")]
    NoPlugins,
    #[error("the source holds several plugins: {}", .0.join(", "))]
    PluginChoose(Vec<String>),
    #[error(transparent)]
    Update(#[from] UpdateError),
}

impl CoreError {
    #[must_use]
    pub fn key(&self) -> &str {
        match self {
            Self::Upload(TaskError::Failed { key, .. }) => key,
            Self::Upload(TaskError::Cancelled) => "core.unavailable",
            Self::Auth(e) => e.key(),
            Self::Random(_) => "core.unavailable",
            Self::Refused(r) => r.key,
            Self::Registry(e) => e.key(),
            Self::Answer(e) => e.key(),
            Self::Config(ConfigError::Unknown(_)) => "core.unknown_setting",
            Self::Config(ConfigError::Locked(_)) => "core.locked_setting",
            Self::Config(ConfigError::Invalid(_)) => "core.invalid_value",
            Self::Config(_) | Self::UnknownOp(_) => "core.unavailable",
            Self::NoTask => "core.no_task",
            Self::Closing => "core.closing",
            Self::NoPlugins => "core.no_plugins",
            Self::PluginChoose(_) => "core.plugin_choose",
            Self::Update(e) => e.key(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FrontendOp {
    Help,
    Ping,
    Stats,
    StatsSystem,
    Memory,
    Log,
    Restart,
    RestartSessions,
    Update,
    Shell,
    ExportSession,
    Audit,
}

impl FrontendOp {
    pub const ALL: [Self; 12] = [
        Self::Help,
        Self::Ping,
        Self::Stats,
        Self::StatsSystem,
        Self::Memory,
        Self::Log,
        Self::Restart,
        Self::RestartSessions,
        Self::Update,
        Self::Shell,
        Self::ExportSession,
        Self::Audit,
    ];

    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Help => "help",
            Self::Ping => "ping",
            Self::Stats => "stats",
            Self::StatsSystem => "stats_system",
            Self::Memory => "memory",
            Self::Log => "log",
            Self::Restart => "restart",
            Self::RestartSessions => "restart_sessions",
            Self::Update => "update",
            Self::Shell => "shell",
            Self::ExportSession => "export_session",
            Self::Audit => "audit",
        }
    }
}

#[derive(Clone, Default)]
pub struct Media {
    pub thumbnailer: Option<Arc<dyn Thumbnailer>>,
    pub prober: Option<Arc<dyn Prober>>,
}

impl fmt::Debug for Media {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Media").field("built", &self.thumbnailer.is_some()).finish()
    }
}

#[derive(Debug)]
pub struct Parts {
    pub store: Arc<dyn Store>,
    pub config: Arc<Config>,
    pub auth: Auth,
    pub gates: Gates,
    pub resolvers: Registry<dyn Resolver>,
    pub downloaders: Registry<dyn Downloader>,
    pub uploaders: Registry<dyn Uploader>,
    pub cloners: Registry<dyn Cloner>,
    pub search: Registry<dyn Search>,
    pub remotes: Registry<dyn Remote>,
    pub accounts: Registry<dyn Account>,
    pub seedr_links: Option<Arc<dyn SeedrLinks>>,
    pub pipeline: Pipeline,
    pub media: Media,
    pub events: Arc<Events>,
    pub prompt_timeout: Duration,
    pub downloads: PathBuf,
    pub clock: Arc<dyn Clock>,
}

struct Ops {
    submit: OpSpec,
    list_tasks: OpSpec,
    cancel: OpSpec,
    cancel_all: OpSpec,
    force_start: OpSpec,
    answer: OpSpec,
    get_user_setting: OpSpec,
    set_user_setting: OpSpec,
    get_bot_setting: OpSpec,
    set_bot_setting: OpSpec,
    authorize_user: OpSpec,
    unauthorize_user: OpSpec,
    authorize_chat: OpSpec,
    unauthorize_chat: OpSpec,
    blacklist: OpSpec,
    unblacklist: OpSpec,
    add_sudo: OpSpec,
    remove_sudo: OpSpec,
    list_users: OpSpec,
    broadcast: OpSpec,
    plugins: OpSpec,
    plugin_admin: OpSpec,
    frontend: Vec<OpSpec>,
    all: HashMap<String, OpSpec>,
}

pub struct Core {
    auth: Auth,
    config: Arc<Config>,
    tunnel: Arc<Tunnel>,
    gates: Gates,
    downloaders: Arc<Registry<dyn Downloader>>,
    uploaders: Arc<Registry<dyn Uploader>>,
    cloners: Arc<Registry<dyn Cloner>>,
    search: Arc<Registry<dyn Search>>,
    remotes: Arc<Registry<dyn Remote>>,
    accounts: Registry<dyn Account>,
    seedr_links: Option<Arc<dyn SeedrLinks>>,
    executor: Arc<dyn Executor>,
    tasks: Arc<Tasks>,
    ops: Ops,
    audit: Audit,
    records: tokio::sync::Mutex<()>,
    logins: Logins,
    web_writes: tokio::sync::Mutex<()>,
    plugins: Option<Arc<dyn Plugins>>,
    updater: Option<Arc<dyn Updater>>,
    rss: rss::Rss,
}

impl fmt::Debug for Core {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Core").field("tasks", &self.tasks.lock().live.len()).finish_non_exhaustive()
    }
}

impl Core {
    #[must_use]
    pub fn upload_hosts(&self) -> Vec<String> {
        crate::runtime::hosts::known(&self.uploaders)
    }

    pub fn new(parts: Parts) -> Result<Self, CoreError> {
        let all = operations();
        let op = |name: &'static str| all.iter().find(|o| o.name == name).cloned().ok_or(CoreError::UnknownOp(name));
        let ops = Ops {
            submit: op("submit")?,
            list_tasks: op("list_tasks")?,
            cancel: op("cancel")?,
            cancel_all: op("cancel_all")?,
            force_start: op("force_start")?,
            answer: op("answer")?,
            get_user_setting: op("get_user_setting")?,
            set_user_setting: op("set_user_setting")?,
            get_bot_setting: op("get_bot_setting")?,
            set_bot_setting: op("set_bot_setting")?,
            authorize_user: op("authorize_user")?,
            unauthorize_user: op("unauthorize_user")?,
            authorize_chat: op("authorize_chat")?,
            unauthorize_chat: op("unauthorize_chat")?,
            blacklist: op("blacklist")?,
            unblacklist: op("unblacklist")?,
            add_sudo: op("add_sudo")?,
            remove_sudo: op("remove_sudo")?,
            list_users: op("list_users")?,
            broadcast: op("broadcast")?,
            plugins: op("plugins")?,
            plugin_admin: op("plugin_admin")?,
            frontend: FrontendOp::ALL.iter().map(|f| op(f.name())).collect::<Result<_, _>>()?,
            all: all.iter().map(|o| (o.name.clone(), o.clone())).collect(),
        };
        let audit = Audit::new(Arc::clone(&parts.store), Arc::clone(&parts.clock));
        let prompts = Arc::new(Prompts::new(Arc::clone(&parts.events), parts.prompt_timeout));
        let vault = Arc::new(Vault::new(&parts));
        let daily = Daily::new(Arc::clone(&parts.store), Arc::clone(&parts.clock));
        let tasks = Arc::new(Tasks {
            daily,
            store: parts.store,
            events: parts.events,
            prompts,
            downloads: parts.downloads,
            vault,
            media: parts.media,
            clock: parts.clock,
            table: Mutex::new(Table {
                next: 1,
                live: HashMap::new(),
                ended: VecDeque::new(),
                queue: Queue::new(Arc::clone(&parts.config) as Arc<dyn Settings>),
                merges: Merges::default(),
            }),
            moving: tokio::sync::Mutex::default(),
            closing: AtomicBool::new(false),
        });
        let downloaders = Arc::new(parts.downloaders);
        let uploaders = Arc::new(parts.uploaders);
        let cloners = Arc::new(parts.cloners);
        let search = Arc::new(parts.search);
        let remotes = Arc::new(parts.remotes);
        let rss = rss::Rss::new(&*parts.config);
        let executor = Arc::new(LocalExecutor {
            pipeline: parts.pipeline,
            resolvers: Arc::new(parts.resolvers),
            downloaders: Arc::clone(&downloaders),
            uploaders: Arc::clone(&uploaders),
            cloners: Arc::clone(&cloners),
            host: Arc::clone(&tasks) as Arc<dyn Host>,
        });
        Ok(Self {
            auth: parts.auth,
            config: parts.config,
            tunnel: Arc::new(Tunnel::default()),
            gates: parts.gates,
            downloaders,
            uploaders,
            cloners,
            search,
            remotes,
            accounts: parts.accounts,
            seedr_links: parts.seedr_links,
            executor,
            tasks,
            ops,
            audit,
            records: tokio::sync::Mutex::default(),
            logins: Logins::default(),
            web_writes: tokio::sync::Mutex::new(()),
            plugins: None,
            updater: None,
            rss,
        })
    }

    #[must_use]
    pub fn events(&self) -> broadcast::Receiver<Arc<Event>> {
        self.tasks.events.subscribe()
    }

    pub async fn identify(&self, telegram: i64) -> Result<UserId, CoreError> {
        Ok(self.auth.identify(telegram).await?)
    }

    pub async fn telegram_id(&self, user: UserId) -> Result<Option<i64>, CoreError> {
        Ok(self.auth.telegram_id(user).await?)
    }

    pub async fn allow(&self, actor: &Actor, chat: Option<ChatRef>, op: FrontendOp) -> Result<Role, CoreError> {
        self.check(actor, &self.ops.frontend[op as usize], None, chat).await
    }

    pub(super) fn op(&self, name: &'static str) -> Result<&OpSpec, CoreError> {
        self.ops.all.get(name).ok_or(CoreError::UnknownOp(name))
    }

    pub async fn allow_ops(
        &self,
        actor: &Actor,
        chat: Option<ChatRef>,
        ops: &[&'static str],
    ) -> Result<Role, CoreError> {
        let mut refused = None;
        for name in ops {
            let op = self.ops.all.get(*name).ok_or(CoreError::UnknownOp(name))?;
            match self.auth.check(actor, op, None, chat).await {
                Ok(role) => return Ok(role),
                Err(e) => refused = Some(e),
            }
        }
        let refused = Err(refused.map_or(CoreError::Auth(AuthError::NoRole), CoreError::Auth));
        self.refused(actor, &ops.join("|"), None, refused).await
    }

    pub async fn allow_role(
        &self,
        actor: &Actor,
        chat: Option<ChatRef>,
        needs: Role,
        action: &str,
    ) -> Result<Role, CoreError> {
        let role = match self.auth.role(actor.user, chat).await {
            Ok(role) if role < needs => Err(AuthError::Needs(needs).into()),
            checked => checked.map_err(CoreError::from),
        };
        self.refused(actor, action, None, role).await
    }

    pub async fn has_role(&self, actor: &Actor, chat: Option<ChatRef>, needs: Role) -> bool {
        self.auth.role(actor.user, chat).await.is_ok_and(|role| role >= needs)
    }

    pub async fn run_ticks(&self, period: Duration, stop: &CancellationToken) {
        let ticks = async {
            let mut every = tokio::time::interval(period);
            while stop.run_until_cancelled(every.tick()).await.is_some() {
                self.tasks.progressed();
                self.tasks.events.tick();
            }
        };
        let trims = async {
            let mut daily = tokio::time::interval(audit::TRIM);
            while stop.run_until_cancelled(daily.tick()).await.is_some() {
                stop.run_until_cancelled(self.trim_audit()).await;
            }
        };
        futures_util::future::join(ticks, trims).await;
    }

    #[must_use]
    pub fn stop_tasks(&self) -> Vec<StoredTask> {
        self.tasks.closing.store(true, SeqCst);
        let table = self.tasks.lock();
        table
            .live
            .iter()
            .map(|(&id, live)| {
                live.ctx.cancel.cancel();
                record(id, &live.spec, live.state, live.paid.load(SeqCst), live.sent.clone())
            })
            .collect()
    }
}

#[cfg(test)]
mod tests;
