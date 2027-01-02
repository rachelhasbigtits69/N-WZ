//! Browser session and API token records, keyed by hashes: the store never holds a cookie or token. `Session`: web
//! login with expiry; `ApiToken`: keeps only the secret's hash.

use rmlx_types::{TokenScope, UserId};
use serde::{Deserialize, Serialize};

use super::Record;
use crate::Collection;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Session {
    pub hash: String,
    pub user: UserId,
    pub csrf: String,
    pub created: u64,
    pub seen: u64,
    pub expires: u64,
}

impl Record for Session {
    const COLLECTION: Collection = Collection::Sessions;
    fn key(&self) -> String {
        self.hash.clone()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApiToken {
    pub id: String,
    pub hash: String,
    pub user: UserId,
    pub scope: TokenScope,
    pub name: String,
    pub created: u64,
    pub expires: Option<u64>,
    pub last_used: Option<u64>,
}

impl Record for ApiToken {
    const COLLECTION: Collection = Collection::ApiTokens;
    fn key(&self) -> String {
        self.id.clone()
    }
}
