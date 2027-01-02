//! The pool of Telegram clients built from settings. `Pool`: `start`, `run`, `reload` (old clients survive a bad
//! setting), `user_client`, `forget`; `Connect`, `VaeGram`: log clients in; `Clients`: the set. Secrets and proxy
//! passwords never appear in errors. A failing helper is skipped; main bot or user session failures stop the start.

use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, PoisonError, RwLock};
use std::time::Duration;

use async_trait::async_trait;
use rmlx_types::{OptionValue, Secret, Settings};
use thiserror::Error;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;
use tracing::warn;
use vaegram::Client;
use vaegram::connection::Proxy;
use vaegram::session::RateLimits;

use crate::session::{Session, SessionError};
use crate::users::{Held, Users};

pub const SPLIT: u64 = 2000 << 20;
pub const PREMIUM_SPLIT: u64 = 4000 << 20;
pub const RECONNECT: (Duration, Duration) = (Duration::from_secs(1), Duration::from_secs(60));

#[derive(Debug, Clone)]
pub enum Login {
    Bot(Secret),
    User(Session),
}

#[derive(Debug, Clone)]
pub struct Spec {
    pub setting: String,
    pub login: Login,
    pub updates: bool,
    pub proxy: Option<Secret>,
    pub api_id: i32,
    pub api_hash: Secret,
}

#[derive(Debug, Error)]
pub enum PoolError {
    #[error("{0} isn't set")]
    Missing(&'static str),
    #[error(transparent)]
    Session(#[from] SessionError),
    #[error("{setting} isn't a proxy: {reason}")]
    Proxy { setting: String, reason: String },
    #[error("{setting}: flood wait of {wait:?}")]
    Flood { setting: String, wait: Duration },
    #[error("{setting}: {reason}")]
    Connect { setting: String, reason: String },
}

#[async_trait]
pub trait Connect: Send + Sync + fmt::Debug {
    async fn connect(&self, spec: &Spec) -> Result<Client, vaegram::Error>;
}

#[derive(Debug)]
pub struct VaeGram;

#[async_trait]
impl Connect for VaeGram {
    async fn connect(&self, spec: &Spec) -> Result<Client, vaegram::Error> {
        let mut builder = Client::builder(&spec.setting, spec.api_id, spec.api_hash.expose()).in_memory();
        if !spec.updates {
            builder = builder.no_updates();
        }
        if let Some(proxy) = &spec.proxy {
            builder = builder.proxy(proxy.expose().parse()?);
        }
        match &spec.login {
            Login::Bot(token) => {
                let client = builder.connect().await?;
                client.sign_in_bot(token.expose()).await?;
                Ok(client)
            }
            Login::User(session) => {
                builder
                    .session_string(session.string.expose())
                    .rate_limits(RateLimits::user_account())
                    .flood_sleep_threshold(Duration::from_secs(60))
                    .connect()
                    .await
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct Clients {
    pub bot: Client,
    pub user: Option<Client>,
    pub split: u64,
    pub helper_bots: Vec<Client>,
    pub helper_users: Vec<Client>,
    pub stream_bots: Vec<Client>,
}

impl Clients {
    fn all(self) -> impl Iterator<Item = Client> {
        [self.bot].into_iter().chain(self.user).chain(self.helper_bots).chain(self.helper_users).chain(self.stream_bots)
    }
}

pub struct Pool {
    settings: Arc<dyn Settings>,
    connect: Arc<dyn Connect>,
    reloads: AtomicU64,
    clients: RwLock<Clients>,
    users: Users,
}

impl fmt::Debug for Pool {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Pool").field("connect", &self.connect).field("clients", &self.clients).finish_non_exhaustive()
    }
}

pub type OnBot<'a> = &'a (dyn Fn(&Client) + Sync);

impl Pool {
    pub async fn start(settings: Arc<dyn Settings>, connect: Arc<dyn Connect>) -> Result<Self, PoolError> {
        let clients = build(&*settings, &*connect).await?;
        Ok(Self {
            settings,
            connect,
            reloads: AtomicU64::new(0),
            clients: RwLock::new(clients),
            users: Users::default(),
        })
    }

    pub async fn run(&self, stop: &CancellationToken, on_bot: OnBot<'_>) {
        let (shortest, longest) = RECONNECT;
        let mut wait = shortest;
        loop {
            let reloads = self.reloads.load(Ordering::SeqCst);
            let bot = self.clients().bot;
            let started = Instant::now();
            let Some(ended) = stop.run_until_cancelled(bot.run()).await else { return };
            if self.reloads.load(Ordering::SeqCst) != reloads {
                continue;
            }
            if started.elapsed() > longest {
                wait = shortest;
            }
            let reason = ended.err().map(|e| e.to_string());
            warn!(error = reason.as_deref().unwrap_or("stopped"), ?wait, "the main bot ended; connecting again");
            if stop.run_until_cancelled(tokio::time::sleep(wait)).await.is_none() {
                return;
            }
            if let Err(error) = self.reload(on_bot).await {
                warn!(%error, "the main bot couldn't connect again");
            }
            wait = (wait * 2).min(longest);
        }
    }

    #[must_use]
    pub fn clients(&self) -> Clients {
        self.clients.read().unwrap_or_else(PoisonError::into_inner).clone()
    }

    #[must_use]
    pub fn counts(&self) -> (usize, usize) {
        let clients = self.clients.read().unwrap_or_else(PoisonError::into_inner);
        let pooled = 1
            + usize::from(clients.user.is_some())
            + clients.helper_bots.len()
            + clients.helper_users.len()
            + clients.stream_bots.len();
        (pooled, self.users.len())
    }

    pub async fn reload(&self, on_bot: OnBot<'_>) -> Result<(), PoolError> {
        let clients = build(&*self.settings, &*self.connect).await?;
        on_bot(&clients.bot);
        let old = std::mem::replace(&mut *self.clients.write().unwrap_or_else(PoisonError::into_inner), clients);
        self.reloads.fetch_add(1, Ordering::SeqCst);
        old.all().for_each(|client| client.stop());
        self.users.clear();
        Ok(())
    }

    pub fn forget(&self, user: u64) {
        self.users.forget(user);
    }

    pub async fn user_client(&self, user: u64, string: &str) -> Result<Held, PoolError> {
        if let Some(client) = self.users.get(user, string) {
            return Ok(client);
        }
        let settings = &*self.settings;
        let (api_id, api_hash, proxy) = api(settings)?;
        let login = Login::User(Session::parse("USER_SESSION", string)?);
        let generation = self.users.generation(user);
        let spec = Spec { setting: "USER_SESSION".into(), login, updates: false, proxy, api_id, api_hash };
        let client = open(&*self.connect, &spec).await?;
        let int = |key, default| match settings.get(key) {
            Some(OptionValue::Int(n)) => u64::try_from(n).unwrap_or(default),
            _ => default,
        };
        let (max, idle) = (int("USER_SESSION_MAX_CLIENTS", 8), Duration::from_secs(int("USER_SESSION_IDLE", 600)));
        let max = usize::try_from(max).unwrap_or(usize::MAX);
        self.users.insert(user, generation, string, client, max, idle).ok_or_else(|| PoolError::Connect {
            setting: "USER_SESSION".into(),
            reason: "the session was locked during login".into(),
        })
    }
}

fn api(settings: &dyn Settings) -> Result<(i32, Secret, Option<Secret>), PoolError> {
    let api_id = match settings.get("TELEGRAM_API") {
        Some(OptionValue::Int(id)) if id != 0 => i32::try_from(id).map_err(|_| PoolError::Missing("TELEGRAM_API"))?,
        _ => return Err(PoolError::Missing("TELEGRAM_API")),
    };
    let api_hash = Secret::new(text(settings, "TELEGRAM_HASH").ok_or(PoolError::Missing("TELEGRAM_HASH"))?);
    Ok((api_id, api_hash, proxy("TG_PROXY", text(settings, "TG_PROXY"))?))
}

fn text(settings: &dyn Settings, key: &str) -> Option<String> {
    match settings.get(key) {
        Some(OptionValue::Str(value)) if !value.trim().is_empty() => Some(value),
        _ => None,
    }
}

fn proxy(setting: &str, value: Option<String>) -> Result<Option<Secret>, PoolError> {
    let Some(value) = value else { return Ok(None) };
    match value.parse::<Proxy>() {
        Ok(_) => Ok(Some(Secret::new(value))),
        Err(e) => Err(PoolError::Proxy { setting: setting.into(), reason: e.to_string() }),
    }
}

fn list(settings: &dyn Settings, key: &str) -> Vec<String> {
    match settings.get(key) {
        Some(OptionValue::List(items)) => items
            .into_iter()
            .filter_map(|item| match item {
                OptionValue::Str(value) => Some(value),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

fn proxies(settings: &dyn Settings, key: &str, fallback: Option<&Secret>) -> Vec<Result<Option<Secret>, PoolError>> {
    let lines = text(settings, key).unwrap_or_default();
    lines
        .lines()
        .enumerate()
        .map(|(n, line)| match line.trim() {
            "" | "none" => Ok(fallback.cloned()),
            line => proxy(&format!("{key} line {}", n + 1), Some(line.to_owned())),
        })
        .collect()
}

async fn build(settings: &dyn Settings, connect: &dyn Connect) -> Result<Clients, PoolError> {
    let (api_id, api_hash, tg_proxy) = api(settings)?;
    let spec = |setting: String, login, proxy| Spec {
        setting,
        login,
        updates: false,
        proxy,
        api_id,
        api_hash: api_hash.clone(),
    };
    let token = text(settings, "BOT_TOKEN").ok_or(PoolError::Missing("BOT_TOKEN"))?;
    let main = Spec { updates: true, ..spec("BOT_TOKEN".into(), Login::Bot(Secret::new(token)), tg_proxy.clone()) };
    let bot = open(connect, &main).await?;
    let (mut user, mut split) = (None, SPLIT);
    if let Some(string) = text(settings, "USER_SESSION_STRING") {
        let session = Session::parse("USER_SESSION_STRING", &string)?;
        let client = open(connect, &spec("USER_SESSION_STRING".into(), Login::User(session), tg_proxy.clone())).await?;
        let me = client.get_me().await.map_err(|e| failed("USER_SESSION_STRING", e))?;
        if me.is_premium {
            split = PREMIUM_SPLIT;
        }
        user = Some(client);
    }
    let paired = |key, proxies: Vec<Result<Option<Secret>, PoolError>>| {
        let (fallback, mut proxies) = (tg_proxy.clone(), proxies.into_iter());
        list(settings, key).into_iter().enumerate().map(move |(n, value)| {
            (format!("{key} #{}", n + 1), value, proxies.next().unwrap_or_else(|| Ok(fallback.clone())))
        })
    };
    let mut helper_bots = Vec::new();
    for (setting, token, proxy) in paired("HELPER_TOKENS", proxies(settings, "HELPER_BOT_PROXIES", tg_proxy.as_ref())) {
        let spec = proxy.map(|proxy| spec(setting, Login::Bot(Secret::new(token)), proxy));
        helper_bots.extend(helper(connect, spec).await);
    }
    let mut helper_users = Vec::new();
    for (setting, string, proxy) in
        paired("HELPER_STRINGS", proxies(settings, "HELPER_USER_PROXIES", tg_proxy.as_ref()))
    {
        let spec =
            proxy.and_then(|proxy| Ok(spec(setting.clone(), Login::User(Session::parse(setting, &string)?), proxy)));
        helper_users.extend(helper(connect, spec).await);
    }
    let mut stream_bots = Vec::new();
    for (setting, token, proxy) in paired("STREAM_TOKENS", Vec::new()) {
        let spec = proxy.map(|proxy| spec(setting, Login::Bot(Secret::new(token)), proxy));
        stream_bots.extend(helper(connect, spec).await);
    }
    Ok(Clients { bot, user, split, helper_bots, helper_users, stream_bots })
}

async fn helper(connect: &dyn Connect, spec: Result<Spec, PoolError>) -> Option<Client> {
    let opened = match spec {
        Ok(spec) => open(connect, &spec).await,
        Err(e) => Err(e),
    };
    opened.inspect_err(|error| warn!(%error, "a helper client is left out")).ok()
}

async fn open(connect: &dyn Connect, spec: &Spec) -> Result<Client, PoolError> {
    connect.connect(spec).await.map_err(|e| failed(&spec.setting, e))
}

fn failed(setting: &str, e: vaegram::Error) -> PoolError {
    let setting = setting.into();
    match e.flood_wait() {
        Some(wait) => PoolError::Flood { setting, wait },
        None => PoolError::Connect { setting, reason: e.to_string() },
    }
}

#[cfg(test)]
mod tests;
