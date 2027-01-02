//! Roles, blacklist and authorized chats; only a user's Telegram id, which never changes, is cached, so changes apply
//! to the next call, and failed lookups refuse. `decide`: the whole rule set for a known role; `Auth::identify`: random
//! user id per Telegram id; `check`: authorizes a call; `role`: the caller's role; `web`: who may use
//! the website, which `/authorize` alone doesn't give; `chat_authorized`: chat or topic grants. Owner comes from config only; `SUDO_USERS` and `BLACKLIST_USERS` add to the stored grants.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::hash::{BuildHasher, RandomState};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::UNIX_EPOCH;

use rmlx_store::{Blacklist, Chat, Identity, Store, StoreError, User, Verified};
use rmlx_types::{Actor, ChatRef, OpSpec, OptionValue, Role, Settings, UserId};
use thiserror::Error;

use crate::clock::Clock;

#[derive(Debug, Error)]
pub enum AuthError {
    #[error("no role")]
    NoRole,
    #[error("blacklisted")]
    Blacklisted,
    #[error("needs {0:?}")]
    Needs(Role),
    #[error("the target is the owner or a sudo user")]
    Protected,
    #[error("granted in the config")]
    FromConfig,
    #[error(transparent)]
    Store(#[from] StoreError),
}

impl AuthError {
    #[must_use]
    pub const fn key(&self) -> &'static str {
        match self {
            Self::NoRole | Self::Needs(Role::User) => "auth.no_role",
            Self::Blacklisted => "auth.blacklisted",
            Self::Needs(Role::Sudo) => "auth.sudo_only",
            Self::Needs(Role::Owner) => "auth.owner_only",
            Self::Protected => "auth.protected",
            Self::FromConfig => "auth.from_config",
            Self::Store(_) => "auth.unavailable",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum On {
    Own,
    Other(Option<Role>),
}

pub fn decide(role: Role, op: &OpSpec, on: On) -> Result<(), AuthError> {
    if role < op.role {
        return Err(AuthError::Needs(op.role));
    }
    match on {
        On::Own => Ok(()),
        On::Other(_) if role < Role::Sudo => Err(AuthError::Needs(Role::Sudo)),
        On::Other(Some(Role::Sudo | Role::Owner)) if role == Role::Sudo => Err(AuthError::Protected),
        On::Other(_) => Ok(()),
    }
}

#[derive(Clone)]
pub struct Auth {
    store: Arc<dyn Store>,
    config: Arc<dyn Settings>,
    first_contact: Arc<tokio::sync::Mutex<()>>,
    known: Arc<Mutex<HashMap<UserId, i64>>>,
    clock: Arc<dyn Clock>,
}

impl fmt::Debug for Auth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Auth").field("store", &self.store).finish_non_exhaustive()
    }
}

impl Auth {
    #[must_use]
    pub fn new(store: Arc<dyn Store>, config: Arc<dyn Settings>, clock: Arc<dyn Clock>) -> Self {
        Self { store, config, first_contact: Arc::default(), known: Arc::default(), clock }
    }

    #[must_use]
    pub fn now(&self) -> u64 {
        self.clock.now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
    }

    pub async fn identify(&self, telegram: i64) -> Result<UserId, AuthError> {
        let key = format!("telegram:{telegram}");
        if let Some(identity) = self.store.load::<Identity>(&key).await? {
            return Ok(identity.user);
        }
        let _first = self.first_contact.lock().await;
        if let Some(identity) = self.store.load::<Identity>(&key).await? {
            return Ok(identity.user);
        }
        let taken: HashSet<_> = self.store.load_all::<Identity>().await?.into_iter().map(|i| i.user).collect();
        let user = loop {
            let id = UserId(RandomState::new().hash_one(()) >> 1);
            if id.0 > 0 && !taken.contains(&id) && self.store.load::<User>(id.0).await?.is_none() {
                break id;
            }
        };
        self.store.save(&Identity { id: key, user }).await?;
        Ok(user)
    }

    pub async fn verified(&self, user: UserId) -> Result<bool, AuthError> {
        Ok(match self.store.load::<User>(user.0).await?.and_then(|u| u.verified) {
            Some(Verified::Login) => true,
            Some(Verified::Until(until)) => self.now() < until,
            None => false,
        })
    }

    pub async fn telegram_id(&self, user: UserId) -> Result<Option<i64>, AuthError> {
        let known = || self.known.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(&id) = known().get(&user) {
            return Ok(Some(id));
        }
        let ids = self.telegram_ids().await?;
        let id = ids.get(&user).copied();
        *known() = ids;
        Ok(id)
    }

    pub(crate) async fn telegram_ids(&self) -> Result<HashMap<UserId, i64>, AuthError> {
        let identities = self.store.load_all::<Identity>().await?;
        Ok(identities
            .into_iter()
            .filter_map(|i| Some((i.user, i.id.strip_prefix("telegram:")?.parse().ok()?)))
            .collect())
    }

    pub async fn check(
        &self,
        actor: &Actor,
        op: &OpSpec,
        target: Option<UserId>,
        chat: Option<ChatRef>,
    ) -> Result<Role, AuthError> {
        let role = self.role(actor.user, chat).await?;
        let on = match target {
            Some(target) if target != actor.user => On::Other(self.base_role(target).await?),
            _ => On::Own,
        };
        decide(role, op, on)?;
        Ok(role)
    }

    pub async fn role(&self, user: UserId, chat: Option<ChatRef>) -> Result<Role, AuthError> {
        if self.is_owner(user).await? {
            return Ok(Role::Owner);
        }
        let record = self.store.load::<User>(user.0).await?;
        if record.as_ref().and_then(|r| r.blacklist).is_some_and(|b| match b {
            Blacklist::Forever => true,
            Blacklist::Until(until) => self.now() < until,
        }) || self.config_blacklist(user).await?
        {
            return Err(AuthError::Blacklisted);
        }
        if let Some(role) = self.granted(user, record.as_ref()).await? {
            return Ok(role);
        }
        match chat {
            Some(chat) if self.chat_authorized(chat).await? => Ok(Role::User),
            _ => Err(AuthError::NoRole),
        }
    }

    pub(crate) async fn base_role(&self, user: UserId) -> Result<Option<Role>, AuthError> {
        if self.is_owner(user).await? {
            return Ok(Some(Role::Owner));
        }
        let record = self.store.load::<User>(user.0).await?;
        self.granted(user, record.as_ref()).await
    }

    pub(crate) async fn web(&self, user: UserId) -> Result<bool, AuthError> {
        Ok(match self.base_role(user).await? {
            Some(Role::Owner | Role::Sudo) => true,
            Some(Role::User) => self.store.load::<User>(user.0).await?.is_some_and(|u| u.web),
            None => false,
        })
    }

    async fn granted(&self, user: UserId, record: Option<&User>) -> Result<Option<Role>, AuthError> {
        let stored = record.and_then(User::role);
        let config = self.config_sudo(user).await?.then_some(Role::Sudo);
        Ok(stored.max(config))
    }

    pub(crate) async fn is_owner(&self, user: UserId) -> Result<bool, AuthError> {
        let Some(id) = self.config.get("OWNER_ID") else { return Ok(false) };
        Ok(self.telegram_user(&id).await? == Some(user))
    }

    pub(crate) async fn config_sudo(&self, user: UserId) -> Result<bool, AuthError> {
        self.listed("SUDO_USERS", user).await
    }

    pub(crate) async fn config_blacklist(&self, user: UserId) -> Result<bool, AuthError> {
        self.listed("BLACKLIST_USERS", user).await
    }

    pub(crate) fn config_ids(&self, key: &str) -> Vec<OptionValue> {
        match self.config.get(key) {
            Some(OptionValue::List(ids)) => ids,
            _ => Vec::new(),
        }
    }

    async fn listed(&self, key: &str, user: UserId) -> Result<bool, AuthError> {
        let ids = self.config_ids(key);
        if ids.is_empty() {
            return Ok(false);
        }
        Ok(self.telegram_id(user).await?.is_some_and(|id| ids.contains(&OptionValue::Int(id))))
    }

    async fn telegram_user(&self, id: &OptionValue) -> Result<Option<UserId>, AuthError> {
        let OptionValue::Int(id) = id else { return Ok(None) };
        Ok(self.store.load::<Identity>(format!("telegram:{id}")).await?.map(|identity| identity.user))
    }

    pub(crate) fn config_chat(&self, chat: ChatRef) -> bool {
        let configured = self.config_chats();
        [chat, ChatRef { thread: None, ..chat }].iter().any(|c| configured.contains(c))
    }

    pub(crate) fn config_chats(&self) -> Vec<ChatRef> {
        let Some(OptionValue::List(items)) = self.config.get("AUTHORIZED_CHATS") else { return Vec::new() };
        items.iter().flat_map(chats).collect()
    }

    async fn chat_authorized(&self, chat: ChatRef) -> Result<bool, AuthError> {
        if self.config_chat(chat) {
            return Ok(true);
        }
        for c in [chat, ChatRef { thread: None, ..chat }] {
            if self.store.load::<Chat>(Chat::key_of(c)).await?.is_some_and(|r| r.authorized) {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

fn chats(item: &OptionValue) -> Vec<ChatRef> {
    let OptionValue::Str(text) = item else { return Vec::new() };
    let mut parts = text.split('|').map(|part| part.trim().parse::<i64>());
    let Some(Ok(chat)) = parts.next() else { return Vec::new() };
    let threads: Vec<_> = parts.collect();
    if threads.is_empty() {
        return vec![ChatRef { chat, thread: None }];
    }
    threads.into_iter().flatten().map(|thread| ChatRef { chat, thread: Some(thread) }).collect()
}

#[cfg(test)]
mod tests;
