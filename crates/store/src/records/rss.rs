//! A user's RSS subscription record. `RssFeed`: keyed by user and title, holding URL (may carry a key), last handled
//! item, include/exclude filters and the command items start.

use rmlx_types::{Secret, UserId};
use serde::{Deserialize, Serialize};

use super::Record;
use crate::Collection;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RssFeed {
    pub user: UserId,
    pub title: String,
    pub link: Secret,
    pub last_link: Option<String>,
    pub last_title: Option<String>,
    pub include: Vec<Vec<String>>,
    pub exclude: Vec<Vec<String>>,
    pub paused: bool,
    pub command: Option<String>,
    pub sensitive: bool,
    pub tag: Option<String>,
}

impl Record for RssFeed {
    const COLLECTION: Collection = Collection::Rss;
    fn key(&self) -> String {
        format!("{}:{}", self.user.0, self.title)
    }
}
