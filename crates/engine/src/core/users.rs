//! Users, roles, blacklists, verification, PM contacts and chats through the door. `authorize_user`, `add_sudo`,
//! `blacklist`, `authorize_chat` and their reverses, telling when the config still sets it; `users`: stored ones and
//! those the config names; `set_web`: gives or takes the website; `used_today`: the daily limits' counts; `set_verified`, `remember_pm`, `forget_pm`: need no
//! actor, grant no role; `manage`, `edit_user`: check and write under the `records` lock.

use std::collections::BTreeMap;

pub use rmlx_store::{Blacklist, Usage, Verified};
use rmlx_store::{Chat, PmUser, User};
use rmlx_types::{Actor, ChatRef, OpSpec, OptionValue, Role, UserId};

use super::{Core, CoreError};
use crate::access::auth::AuthError;
use crate::config::settings::ConfigError;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Users {
    pub users: Vec<UserInfo>,
    pub chats: Vec<ChatRef>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserInfo {
    pub id: UserId,
    pub telegram: Option<i64>,
    pub role: Option<Role>,
    pub blacklist: Option<Blacklist>,
    pub web: bool,
}

impl Core {
    pub async fn authorize_user(&self, actor: &Actor, chat: Option<ChatRef>, user: UserId) -> Result<(), CoreError> {
        self.manage(actor, chat, &self.ops.authorize_user, user, |u| {
            u.authorized = true;
            Ok(())
        })
        .await
    }

    pub async fn unauthorize_user(&self, actor: &Actor, chat: Option<ChatRef>, user: UserId) -> Result<(), CoreError> {
        let op = &self.ops.unauthorize_user;
        self.manage(actor, chat, op, user, |u| {
            u.authorized = false;
            u.web = false;
            Ok(())
        })
        .await?;
        self.end_lost_web(user).await
    }

    pub async fn set_web(&self, actor: &Actor, chat: Option<ChatRef>, user: UserId, on: bool) -> Result<(), CoreError> {
        let op = if on { &self.ops.authorize_user } else { &self.ops.unauthorize_user };
        self.manage(actor, chat, op, user, |u| {
            u.authorized |= on;
            u.web = on;
            Ok(())
        })
        .await?;
        self.end_lost_web(user).await
    }

    async fn end_lost_web(&self, user: UserId) -> Result<(), CoreError> {
        if self.auth.web(user).await? { Ok(()) } else { self.end_web_access(user).await }
    }

    pub async fn add_sudo(&self, actor: &Actor, chat: Option<ChatRef>, user: UserId) -> Result<(), CoreError> {
        self.manage(actor, chat, &self.ops.add_sudo, user, |u| {
            u.sudo = true;
            Ok(())
        })
        .await
    }

    pub async fn remove_sudo(&self, actor: &Actor, chat: Option<ChatRef>, user: UserId) -> Result<(), CoreError> {
        let from_config = self.auth.config_sudo(user).await?;
        self.manage(actor, chat, &self.ops.remove_sudo, user, |u| {
            if !u.sudo && from_config {
                return Err(AuthError::FromConfig.into());
            }
            u.sudo = false;
            Ok(())
        })
        .await?;
        self.end_lost_web(user).await?;
        if from_config { Err(AuthError::FromConfig.into()) } else { Ok(()) }
    }

    pub async fn blacklist(
        &self,
        actor: &Actor,
        chat: Option<ChatRef>,
        user: UserId,
        minutes: Option<u64>,
    ) -> Result<(), CoreError> {
        let now = self.auth.now();
        let until = |m: u64| now.saturating_add(m.saturating_mul(60)).min(i64::MAX as u64);
        let until = minutes.map_or(Blacklist::Forever, |m| Blacklist::Until(until(m)));
        self.manage(actor, chat, &self.ops.blacklist, user, |u| {
            u.blacklist = Some(until);
            Ok(())
        })
        .await?;
        self.end_web_access(user).await
    }

    pub async fn unblacklist(&self, actor: &Actor, chat: Option<ChatRef>, user: UserId) -> Result<(), CoreError> {
        let from_config = self.auth.config_blacklist(user).await?;
        self.manage(actor, chat, &self.ops.unblacklist, user, |u| {
            if u.blacklist.is_none() && from_config {
                return Err(AuthError::FromConfig.into());
            }
            u.blacklist = None;
            Ok(())
        })
        .await?;
        if from_config { Err(AuthError::FromConfig.into()) } else { Ok(()) }
    }

    pub async fn used_today(&self, user: UserId) -> Result<Usage, CoreError> {
        Ok(self.tasks.daily.today(user, &*self.config).await.map_err(ConfigError::from)?)
    }

    pub async fn users(&self, actor: &Actor, chat: Option<ChatRef>) -> Result<Users, CoreError> {
        self.check(actor, &self.ops.list_users, None, chat).await?;
        let store = &*self.tasks.store;
        let telegram = self.auth.telegram_ids().await?;
        let (sudo, blocked) = (self.auth.config_ids("SUDO_USERS"), self.auth.config_ids("BLACKLIST_USERS"));
        let named = |ids: &[OptionValue], user: UserId| {
            telegram.get(&user).is_some_and(|id| ids.contains(&OptionValue::Int(*id)))
        };
        let config = telegram.keys().copied().filter(|user| named(&sudo, *user) || named(&blocked, *user));
        let mut known: BTreeMap<_, _> = config.map(|user| (user, None)).collect();
        let stored = store.load_all::<User>().await.map_err(ConfigError::from)?;
        known.extend(stored.into_iter().map(|user| (user.id, user.blacklist)));
        let mut users = Vec::new();
        for (id, stored) in known {
            let role = self.auth.base_role(id).await?;
            let forever = role != Some(Role::Owner) && named(&blocked, id);
            let blacklist = if forever { Some(Blacklist::Forever) } else { stored };
            if role.is_some() || blacklist.is_some() {
                let web = self.auth.web(id).await?;
                users.push(UserInfo { id, telegram: telegram.get(&id).copied(), role, blacklist, web });
            }
        }
        Ok(Users { users, chats: self.authorized_chats().await? })
    }

    pub async fn authorized_chats(&self) -> Result<Vec<ChatRef>, CoreError> {
        let mut chats = self.auth.config_chats();
        for stored in self.tasks.store.load_all::<Chat>().await.map_err(ConfigError::from)? {
            if stored.authorized && !chats.contains(&stored.chat) {
                chats.push(stored.chat);
            }
        }
        Ok(chats)
    }

    pub async fn set_verified(&self, user: UserId, verified: Verified) -> Result<(), CoreError> {
        let verified = match verified {
            Verified::Until(until) => Verified::Until(until.min(i64::MAX as u64)),
            Verified::Login => Verified::Login,
        };
        let records = self.records.lock().await;
        self.edit_user(&records, user, |u| {
            u.verified = Some(verified);
            Ok(())
        })
        .await
    }

    pub async fn remember_pm(&self, user: UserId) -> Result<(), CoreError> {
        Ok(self.tasks.store.save(&PmUser { user }).await.map_err(ConfigError::from)?)
    }

    pub async fn forget_pm(&self, user: UserId) -> Result<(), CoreError> {
        Ok(self.tasks.store.remove::<PmUser>(user.0).await.map_err(ConfigError::from)?)
    }

    pub async fn pm_users(&self, actor: &Actor, chat: Option<ChatRef>) -> Result<Vec<(UserId, i64)>, CoreError> {
        self.check(actor, &self.ops.broadcast, None, chat).await?;
        let telegram = self.auth.telegram_ids().await?;
        let pm = self.tasks.store.load_all::<PmUser>().await.map_err(ConfigError::from)?;
        let mut users: Vec<_> = pm.into_iter().filter_map(|p| Some((p.user, *telegram.get(&p.user)?))).collect();
        users.sort_unstable();
        Ok(users)
    }

    pub async fn authorize_chat(&self, actor: &Actor, from: Option<ChatRef>, target: ChatRef) -> Result<(), CoreError> {
        self.set_chat(actor, from, &self.ops.authorize_chat, target, true).await
    }

    pub async fn unauthorize_chat(
        &self,
        actor: &Actor,
        from: Option<ChatRef>,
        target: ChatRef,
    ) -> Result<(), CoreError> {
        self.set_chat(actor, from, &self.ops.unauthorize_chat, target, false).await
    }

    async fn manage(
        &self,
        actor: &Actor,
        chat: Option<ChatRef>,
        op: &OpSpec,
        target: UserId,
        change: impl FnOnce(&mut User) -> Result<(), CoreError>,
    ) -> Result<(), CoreError> {
        let records = self.records.lock().await;
        self.check(actor, op, Some(target), chat).await?;
        if self.auth.is_owner(target).await? {
            return Err(AuthError::Protected.into());
        }
        self.edit_user(&records, target, change).await?;
        self.granted(actor, op, &target.0.to_string()).await;
        Ok(())
    }

    pub(super) async fn edit_user(
        &self,
        _records: &tokio::sync::MutexGuard<'_, ()>,
        id: UserId,
        change: impl FnOnce(&mut User) -> Result<(), CoreError>,
    ) -> Result<(), CoreError> {
        let store = &*self.tasks.store;
        let mut user = store.load::<User>(id.0).await.map_err(ConfigError::from)?.unwrap_or_else(|| User {
            id,
            authorized: false,
            sudo: false,
            web: false,
            blacklist: None,
            settings: BTreeMap::new(),
            session: None,
            verified: None,
        });
        change(&mut user)?;
        Ok(store.save(&user).await.map_err(ConfigError::from)?)
    }

    async fn set_chat(
        &self,
        actor: &Actor,
        from: Option<ChatRef>,
        op: &OpSpec,
        target: ChatRef,
        authorized: bool,
    ) -> Result<(), CoreError> {
        let _records = self.records.lock().await;
        self.check(actor, op, None, from).await?;
        let store = &*self.tasks.store;
        let old = store.load::<Chat>(Chat::key_of(target)).await.map_err(ConfigError::from)?;
        if !authorized && !old.as_ref().is_some_and(|c| c.authorized) && self.auth.config_chat(target) {
            return Err(AuthError::FromConfig.into());
        }
        let chat = Chat { chat: target, authorized, dump: old.is_some_and(|c| c.dump) };
        store.save(&chat).await.map_err(ConfigError::from)?;
        let thread = target.thread.map(|t| format!("|{t}")).unwrap_or_default();
        self.granted(actor, op, &format!("{}{thread}", target.chat)).await;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
