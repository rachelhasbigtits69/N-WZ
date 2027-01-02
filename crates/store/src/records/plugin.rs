//! Plugin records: `Plugin`, `PluginKv` for a plugin's stored values, and `clear_plugin_kv`, which removes all of one
//! plugin's values.

use std::collections::BTreeMap;

use rmlx_types::OptionValue;
use serde::{Deserialize, Serialize};

use super::Record;
use crate::{Collection, Store, StoreError};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Plugin {
    pub name: String,
    pub source: String,
    pub version: String,
    pub sha256: String,
    pub enabled: bool,
    pub permissions: Vec<String>,
    pub settings: BTreeMap<String, OptionValue>,
}

impl Record for Plugin {
    const COLLECTION: Collection = Collection::Plugins;
    fn key(&self) -> String {
        self.name.clone()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginKv {
    pub plugin: String,
    pub key: String,
    pub value: String,
}

impl Record for PluginKv {
    const COLLECTION: Collection = Collection::PluginKv;
    fn key(&self) -> String {
        format!("{}:{}", self.plugin, self.key)
    }
}

impl dyn Store + '_ {
    pub async fn clear_plugin_kv(&self, plugin: &str) -> Result<(), StoreError> {
        let prefix = format!("{plugin}:");
        for (key, _) in self.list(Collection::PluginKv).await? {
            if key.starts_with(&prefix) {
                self.delete(Collection::PluginKv, &key).await?;
            }
        }
        Ok(())
    }
}
