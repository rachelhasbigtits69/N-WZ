//! What the bot saves: one typed `Record` per collection. New fields need `#[serde(default)]` so stored documents
//! still load; `load`, `load_all`, `save`, `remove`: typed access; `Setting`: a runtime override of a bot setting.

mod audit;
mod chat;
mod legacy;
mod plugin;
mod rss;
mod stream;
mod task;
mod usage;
mod user;
mod web;

use std::fmt::Display;

use rmlx_types::OptionValue;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

pub use audit::AuditEntry;
pub use chat::Chat;
pub use legacy::Legacy;
pub use plugin::{Plugin, PluginKv};
pub use rss::RssFeed;
pub use stream::{Playlist, Poster, Stream, StreamIndex};
pub use task::StoredTask;
pub use usage::Usage;
pub use user::{Blacklist, Identity, PmUser, User, Verified};
pub use web::{ApiToken, Session};

use crate::{Collection, Store, StoreError};

pub trait Record: Serialize + DeserializeOwned {
    const COLLECTION: Collection;
    fn key(&self) -> String;
}

impl dyn Store + '_ {
    pub async fn load<R: Record>(&self, key: impl Display) -> Result<Option<R>, StoreError> {
        let doc = self.get(R::COLLECTION, &key.to_string()).await?;
        Ok(doc.map(serde_json::from_value).transpose()?)
    }

    pub async fn load_all<R: Record>(&self) -> Result<Vec<R>, StoreError> {
        let docs = self.list(R::COLLECTION).await?;
        Ok(docs.into_iter().map(|(_, doc)| serde_json::from_value(doc)).collect::<Result<_, _>>()?)
    }

    pub async fn save<R: Record>(&self, record: &R) -> Result<(), StoreError> {
        self.put(R::COLLECTION, &record.key(), &serde_json::to_value(record)?).await
    }

    pub async fn remove<R: Record>(&self, key: impl Display) -> Result<(), StoreError> {
        self.delete(R::COLLECTION, &key.to_string()).await
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Setting {
    pub key: String,
    pub value: OptionValue,
}

impl Record for Setting {
    const COLLECTION: Collection = Collection::Settings;
    fn key(&self) -> String {
        self.key.clone()
    }
}

#[cfg(test)]
pub(crate) mod tests;
