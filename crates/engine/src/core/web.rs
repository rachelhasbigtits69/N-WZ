//! Web identity: one-time login links, browser sessions and API tokens. Only hashes reach the store; no link, cookie,
//! token or CSRF value is logged or shown in errors. `web_login`, `link_user`, `redeem`: make a single-use link,
//! say whose it is, spend it; `web_only`: refuses who has the bot but not the website;
//! `password_login`: signs in the owner only; `open_session`: trusts the caller, who must verify the user first;
//! `session`, `bearer`: find a cookie or token caller; `sessions`, `end_session`: list and end own sessions;
//! `create_token`, `tokens`, `revoke_token`: manage from a browser only; `end_web_access`: ends all a user's access.

use std::collections::HashMap;
use std::fmt;
use std::sync::{Mutex, MutexGuard, PoisonError};

use rmlx_store::{ApiToken, Session};
use rmlx_types::{Actor, ChatRef, OptionValue, Settings, Surface, TokenScope, UserId};
use serde::Serialize;

use super::{Core, CoreError};
use crate::access::gates::Refusal;
use crate::access::secret;
use crate::config::settings::{ConfigError, password_matches};

const LINK_LIFE: u64 = 300;
const LINKS: usize = 10_000;
const IDLE: u64 = 7 * 86_400;
const LIFE: u64 = 30 * 86_400;
const TOUCH: u64 = 60;

#[derive(Debug, Default)]
pub(super) struct Logins(Mutex<HashMap<String, (UserId, u64)>>);

impl Logins {
    fn lock(&self) -> MutexGuard<'_, HashMap<String, (UserId, u64)>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[derive(Clone)]
pub struct NewSession {
    pub cookie: String,
    pub csrf: String,
    pub actor: Actor,
}

impl fmt::Debug for NewSession {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NewSession").field("cookie", &"***").field("csrf", &"***").field("actor", &self.actor).finish()
    }
}

#[derive(Clone)]
pub struct WebSession {
    pub actor: Actor,
    pub csrf: String,
}

impl fmt::Debug for WebSession {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WebSession").field("actor", &self.actor).field("csrf", &"***").finish()
    }
}

#[derive(Clone)]
pub struct NewToken {
    pub token: String,
    pub record: ApiToken,
}

impl fmt::Debug for NewToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NewToken").field("token", &"***").field("record", &self.record).finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SessionInfo {
    pub hash: String,
    pub created: u64,
    pub seen: u64,
    pub expires: u64,
}

fn expired(s: &Session, now: u64) -> bool {
    now >= s.expires || now >= s.seen + IDLE
}

fn refused(key: &'static str) -> CoreError {
    CoreError::Refused(Refusal::new(key, &[]))
}

impl Core {
    pub async fn web_login(&self, actor: &Actor, chat: Option<ChatRef>) -> Result<String, CoreError> {
        self.check(actor, self.op("web_login")?, None, chat).await?;
        self.web_only(actor.user).await?;
        let link = secret::token(16)?;
        let now = self.auth.now();
        let mut logins = self.logins.lock();
        logins.retain(|_, (user, until)| *until > now && *user != actor.user);
        while logins.len() >= LINKS
            && let Some(oldest) = logins.iter().min_by_key(|&(_, &(_, until))| until).map(|(k, _)| k.clone())
        {
            logins.remove(&oldest);
        }
        logins.insert(secret::hash(&link), (actor.user, now + LINK_LIFE));
        Ok(link)
    }

    async fn web_only(&self, user: UserId) -> Result<(), CoreError> {
        if self.auth.web(user).await? { Ok(()) } else { Err(refused("web_auth.not_allowed")) }
    }

    pub async fn link_user(&self, link: &str) -> Result<Option<i64>, CoreError> {
        let now = self.auth.now();
        let found =
            self.logins.lock().get(&secret::hash(link)).filter(|(_, until)| *until > now).map(|(user, _)| *user);
        Ok(match found {
            Some(user) => self.auth.telegram_id(user).await?,
            None => None,
        })
    }

    pub async fn redeem(&self, link: &str) -> Result<NewSession, CoreError> {
        let Some((user, until)) = self.logins.lock().remove(&secret::hash(link)) else {
            return Err(refused("web_auth.failed"));
        };
        if until <= self.auth.now() {
            return Err(refused("web_auth.failed"));
        }
        self.start_session(Actor { user, surface: Surface::Web }, "link").await
    }

    pub async fn password_login(&self, password: &str) -> Result<NewSession, CoreError> {
        let (owner, hash) = match (self.config.get("OWNER_ID"), self.config.get("WEB_ACCESS_PASSWORD")) {
            (Some(OptionValue::Int(owner)), Some(OptionValue::Str(hash))) => (owner, hash),
            _ => return Err(refused("web_auth.failed")),
        };
        let user = self.auth.identify(owner).await?;
        let actor = Actor { user, surface: Surface::Web };
        let given = password.to_owned();
        let empty = given.trim().is_empty();
        let right = tokio::task::spawn_blocking(move || password_matches(&hash, &given)).await;
        if empty || !matches!(right, Ok(true)) {
            self.audit.record(&actor, "web_login", "password", "failed").await;
            return Err(refused("web_auth.failed"));
        }
        self.start_session(actor, "password").await
    }

    pub async fn open_session(&self, user: UserId, how: &str) -> Result<NewSession, CoreError> {
        self.start_session(Actor { user, surface: Surface::Web }, how).await
    }

    async fn start_session(&self, actor: Actor, how: &str) -> Result<NewSession, CoreError> {
        self.check(&actor, self.op("web_login")?, None, None).await?;
        self.web_only(actor.user).await?;
        let now = self.auth.now();
        let cookie = secret::token(32)?;
        let csrf = secret::token(16)?;
        let store = &*self.tasks.store;
        let writes = self.web_writes.lock().await;
        let stale = store.load_all::<Session>().await.map_err(ConfigError::from)?;
        for s in stale.iter().filter(|s| s.user == actor.user && expired(s, now)) {
            store.remove::<Session>(&s.hash).await.map_err(ConfigError::from)?;
        }
        store
            .save(&Session {
                hash: secret::hash(&cookie),
                user: actor.user,
                csrf: csrf.clone(),
                created: now,
                seen: now,
                expires: now + LIFE,
            })
            .await
            .map_err(ConfigError::from)?;
        drop(writes);
        self.audit.record(&actor, "web_login", how, "ok").await;
        Ok(NewSession { cookie, csrf, actor })
    }

    pub async fn session(&self, cookie: &str) -> Result<Option<WebSession>, CoreError> {
        let store = &*self.tasks.store;
        let hash = secret::hash(cookie);
        let Some(s) = store.load::<Session>(&hash).await.map_err(ConfigError::from)? else {
            return Ok(None);
        };
        let now = self.auth.now();
        if expired(&s, now) || !self.auth.web(s.user).await? {
            let writes = self.web_writes.lock().await;
            store.remove::<Session>(&hash).await.map_err(ConfigError::from)?;
            drop(writes);
            return Ok(None);
        }
        if now >= s.seen + TOUCH {
            let writes = self.web_writes.lock().await;
            if let Some(s) = store.load::<Session>(&hash).await.map_err(ConfigError::from)? {
                store.save(&Session { seen: now, ..s }).await.map_err(ConfigError::from)?;
            }
            drop(writes);
        }
        Ok(Some(WebSession { actor: Actor { user: s.user, surface: Surface::Web }, csrf: s.csrf }))
    }

    pub async fn sessions(&self, actor: &Actor) -> Result<Vec<SessionInfo>, CoreError> {
        if actor.surface == Surface::Api {
            return Err(refused("web_auth.not_by_token"));
        }
        self.check(actor, self.op("sessions")?, None, None).await?;
        let now = self.auth.now();
        let mut list: Vec<_> = self
            .tasks
            .store
            .load_all::<Session>()
            .await
            .map_err(ConfigError::from)?
            .into_iter()
            .filter(|s| s.user == actor.user && !expired(s, now))
            .map(|s| SessionInfo { hash: s.hash, created: s.created, seen: s.seen, expires: s.expires })
            .collect();
        list.sort_by_key(|s| std::cmp::Reverse(s.created));
        Ok(list)
    }

    pub async fn end_session(&self, actor: &Actor, hash: &str) -> Result<(), CoreError> {
        if actor.surface == Surface::Api {
            return Err(refused("web_auth.not_by_token"));
        }
        self.check(actor, self.op("end_session")?, None, None).await?;
        let store = &*self.tasks.store;
        let Some(s) = store.load::<Session>(hash).await.map_err(ConfigError::from)? else {
            return Err(refused("web_auth.no_session"));
        };
        if s.user != actor.user {
            return Err(refused("web_auth.no_session"));
        }
        let writes = self.web_writes.lock().await;
        store.remove::<Session>(hash).await.map_err(ConfigError::from)?;
        drop(writes);
        self.audit.record(actor, "end_session", "", "ok").await;
        Ok(())
    }

    pub async fn create_token(
        &self,
        actor: &Actor,
        scope: TokenScope,
        name: &str,
        days: Option<u64>,
    ) -> Result<NewToken, CoreError> {
        if actor.surface == Surface::Api {
            return Err(refused("web_auth.not_by_token"));
        }
        self.check(actor, self.op("create_token")?, None, None).await?;
        let now = self.auth.now();
        let id = secret::hex(8)?;
        let secret = secret::token(32)?;
        let token = format!("rmlx_{id}_{secret}");
        let record = ApiToken {
            id: id.clone(),
            hash: secret::hash(&secret),
            user: actor.user,
            scope,
            name: name.chars().take(64).collect(),
            created: now,
            expires: days.map(|d| now.saturating_add(d.saturating_mul(86_400))),
            last_used: None,
        };
        self.tasks.store.save(&record).await.map_err(ConfigError::from)?;
        self.audit.record(actor, "create_token", &id, "ok").await;
        Ok(NewToken { token, record })
    }

    pub async fn bearer(&self, token: &str) -> Result<Option<(Actor, TokenScope)>, CoreError> {
        let Some((id, secret)) = token.strip_prefix("rmlx_").and_then(|rest| rest.split_once('_')) else {
            return Ok(None);
        };
        let store = &*self.tasks.store;
        let Some(record) = store.load::<ApiToken>(id).await.map_err(ConfigError::from)? else {
            return Ok(None);
        };
        let now = self.auth.now();
        if !secret::same(&secret::hash(secret), &record.hash) || record.expires.is_some_and(|e| now >= e) {
            return Ok(None);
        }
        if !self.auth.web(record.user).await? {
            return Ok(None);
        }
        if record.last_used.is_none_or(|used| now >= used + TOUCH) {
            let writes = self.web_writes.lock().await;
            if let Some(record) = store.load::<ApiToken>(id).await.map_err(ConfigError::from)? {
                store.save(&ApiToken { last_used: Some(now), ..record }).await.map_err(ConfigError::from)?;
            }
            drop(writes);
        }
        Ok(Some((Actor { user: record.user, surface: Surface::Api }, record.scope)))
    }

    pub async fn tokens(&self, actor: &Actor) -> Result<Vec<ApiToken>, CoreError> {
        if actor.surface == Surface::Api {
            return Err(refused("web_auth.not_by_token"));
        }
        self.check(actor, self.op("tokens")?, None, None).await?;
        let mut list: Vec<_> = self
            .tasks
            .store
            .load_all::<ApiToken>()
            .await
            .map_err(ConfigError::from)?
            .into_iter()
            .filter(|t| t.user == actor.user)
            .collect();
        list.sort_by_key(|s| std::cmp::Reverse(s.created));
        Ok(list)
    }

    pub async fn revoke_token(&self, actor: &Actor, id: &str) -> Result<(), CoreError> {
        if actor.surface == Surface::Api {
            return Err(refused("web_auth.not_by_token"));
        }
        self.check(actor, self.op("revoke_token")?, None, None).await?;
        let store = &*self.tasks.store;
        let Some(record) = store.load::<ApiToken>(id).await.map_err(ConfigError::from)? else {
            return Err(refused("web_auth.no_token"));
        };
        if record.user != actor.user {
            return Err(refused("web_auth.no_token"));
        }
        let writes = self.web_writes.lock().await;
        store.remove::<ApiToken>(id).await.map_err(ConfigError::from)?;
        drop(writes);
        self.audit.record(actor, "revoke_token", id, "ok").await;
        Ok(())
    }

    pub(super) async fn end_web_access(&self, user: UserId) -> Result<(), CoreError> {
        let store = &*self.tasks.store;
        let writes = self.web_writes.lock().await;
        let sessions = store.load_all::<Session>().await.map_err(ConfigError::from)?;
        for s in sessions.iter().filter(|s| s.user == user) {
            store.remove::<Session>(&s.hash).await.map_err(ConfigError::from)?;
        }
        let tokens = store.load_all::<ApiToken>().await.map_err(ConfigError::from)?;
        for t in tokens.iter().filter(|t| t.user == user) {
            store.remove::<ApiToken>(&t.id).await.map_err(ConfigError::from)?;
        }
        drop(writes);
        self.logins.lock().retain(|_, (u, _)| *u != user);
        Ok(())
    }
}

#[cfg(test)]
mod tests;
