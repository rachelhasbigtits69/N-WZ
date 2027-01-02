//! The session vault: each user's derived key, never the passphrase, kept for `USER_SESSION_KEY_TTL`; a task reaches
//! its owner's session only through `Sessions::open`, which never falls back to the bot's. `put`, `purge`, `left`:
//! store, wipe, time keys; `end`: stops a waiting unlock; `record`, `sealed_text`: convert stored records.

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use futures_util::FutureExt;
use rmlx_store::Store;
use rmlx_types::{OptionValue, Secret, Sessions, Settings, TaskCtx, TaskError, UserId};

use self::keys::Keys;
use self::unlock::{Unlock, Unlocks};
use crate::access::auth::Auth;
use crate::config::settings::Config;
use crate::core::Parts;
use crate::crypto::sealed::{self, Key, Record, SealError};

mod keys;
mod unlock;

pub use self::unlock::Ended;

pub(crate) const SESSION: &str = "USER_SESSION";
const MAX_TTL: u64 = 30 * 86_400;

const TTL: u64 = 43_200;

pub struct Vault {
    keys: Keys,
    unlocks: Unlocks,
    auth: Auth,
    config: Arc<Config>,
    store: Arc<dyn Store>,
}

impl fmt::Debug for Vault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Vault").finish_non_exhaustive()
    }
}

impl Vault {
    pub(crate) fn new(parts: &Parts) -> Self {
        Self {
            keys: Keys::default(),
            unlocks: Unlocks::default(),
            auth: parts.auth.clone(),
            config: Arc::clone(&parts.config),
            store: Arc::clone(&parts.store),
        }
    }

    fn ttl(&self) -> Duration {
        let ttl = match self.config.get("USER_SESSION_KEY_TTL") {
            Some(OptionValue::Int(seconds)) => u64::try_from(seconds).unwrap_or(0),
            _ => 0,
        };
        Duration::from_secs(if ttl == 0 { TTL } else { ttl.min(MAX_TTL) })
    }

    pub(crate) async fn aad(&self, user: UserId) -> Result<Vec<u8>, TaskError> {
        match self.auth.telegram_id(user).await {
            Ok(Some(telegram)) => Ok(sealed::session_aad(telegram)),
            Ok(None) => Err(TaskError::failed("vault.modified", "the user has no Telegram id")),
            Err(e) => Err(TaskError::failed("vault.modified", e.to_string())),
        }
    }

    pub(crate) fn purge(&self, user: UserId) -> bool {
        self.keys.purge(user)
    }

    pub(crate) fn put(&self, user: UserId, key: Key) {
        self.keys.put(user, key, self.ttl());
    }

    pub(crate) fn left(&self, user: UserId) -> Option<Duration> {
        self.keys.left(user)
    }

    pub(crate) fn end(&self, user: UserId, why: Ended) {
        self.unlocks.end(user, why);
    }
}

pub(crate) fn record(text: &str) -> Result<Record, TaskError> {
    serde_json::from_str(text).map_err(|e| TaskError::failed("vault.modified", e.to_string()))
}

pub(crate) fn sealed_text(record: &Record) -> Result<String, SealError> {
    serde_json::to_string(record).map_err(|_| SealError::Failed)
}

#[async_trait]
impl Sessions for Vault {
    async fn open(&self, user: UserId, ctx: &TaskCtx) -> Result<Option<Secret>, TaskError> {
        let text = match ctx.settings.get(SESSION) {
            Some(OptionValue::Str(text)) if !text.is_empty() => text,
            _ => return Ok(None),
        };
        let record = record(&text)?;
        let aad = self.aad(user).await?;
        loop {
            if let Some(session) = self.keys.open(user, &aad, &record) {
                return Ok(Some(session));
            }
            if ctx.cancel.is_cancelled() {
                return Err(TaskError::Cancelled);
            }
            let start = |ended| {
                let unlock = Unlock {
                    ctx: ctx.clone(),
                    user,
                    text: text.clone(),
                    record: record.clone(),
                    aad: aad.clone(),
                    keys: self.keys.clone(),
                    ttl: self.ttl(),
                    store: Arc::clone(&self.store),
                };
                unlock.run(ended).boxed()
            };
            match self.unlocks.join(user, &ctx.cancel, start).await {
                (Err(TaskError::Cancelled), false) => {}
                (opened, _) => return opened.map(Some),
            }
        }
    }
}
