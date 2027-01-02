//! User, identity and PM records. `User`: keyed by `UserId`; `sudo`, `authorized` and `web`, the website, are separate
//! grants; verify token never stored; `StoredUser`: converts the older single-role form; `Blacklist`, `Verified`: expiring states;
//! `Identity`: a login method; `PmUser`: broadcast recipients.

use std::collections::BTreeMap;

use rmlx_types::{OptionValue, Role, Secret, UserId};
use serde::{Deserialize, Serialize};

use super::Record;
use crate::Collection;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(from = "StoredUser")]
pub struct User {
    pub id: UserId,
    pub authorized: bool,
    pub sudo: bool,
    pub web: bool,
    pub blacklist: Option<Blacklist>,
    pub settings: BTreeMap<String, OptionValue>,
    pub session: Option<Secret>,
    pub verified: Option<Verified>,
}

#[derive(Deserialize)]
struct StoredUser {
    id: UserId,
    #[serde(default)]
    authorized: bool,
    #[serde(default)]
    sudo: bool,
    #[serde(default)]
    web: bool,
    #[serde(default)]
    role: Option<Role>,
    blacklist: Option<Blacklist>,
    settings: BTreeMap<String, OptionValue>,
    session: Option<Secret>,
    #[serde(default)]
    verified: Option<Verified>,
}

impl From<StoredUser> for User {
    fn from(u: StoredUser) -> Self {
        Self {
            id: u.id,
            authorized: u.authorized || u.role == Some(Role::User),
            sudo: u.sudo || u.role == Some(Role::Sudo),
            web: u.web,
            blacklist: u.blacklist,
            settings: u.settings,
            session: u.session,
            verified: u.verified,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Blacklist {
    Forever,
    Until(u64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Verified {
    Until(u64),
    Login,
}

impl User {
    #[must_use]
    pub fn role(&self) -> Option<Role> {
        if self.sudo { Some(Role::Sudo) } else { self.authorized.then_some(Role::User) }
    }
}

impl Record for User {
    const COLLECTION: Collection = Collection::Users;
    fn key(&self) -> String {
        self.id.0.to_string()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Identity {
    pub id: String,
    pub user: UserId,
}

impl Record for Identity {
    const COLLECTION: Collection = Collection::Identities;
    fn key(&self) -> String {
        self.id.clone()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PmUser {
    pub user: UserId,
}

impl Record for PmUser {
    const COLLECTION: Collection = Collection::PmUsers;
    fn key(&self) -> String {
        self.user.0.to_string()
    }
}
