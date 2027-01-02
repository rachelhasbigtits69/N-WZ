//! The core's seam to the plugin host, so the engine never depends on wasmtime. `Plugins`: list, marketplace, install,
//! approve, enable, update, uninstall and settings; `InstalledPlugin`, `ApprovalCard`, `PluginSetting`, `InstallFrom`,
//! `PluginError`. Changes apply at restart; installs start disabled.

use std::fmt;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstalledPlugin {
    pub name: String,
    pub version: String,
    pub kind: String,
    pub description: String,
    pub author: String,
    pub source: String,
    pub state: PluginState,
    pub commands: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum PluginState {
    Unapproved,
    Disabled,
    Enabled,
    Failed(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexEntry {
    pub id: String,
    pub name: String,
    pub version: String,
    pub author: String,
    pub description: String,
    pub icon: String,
    pub tags: Vec<String>,
    pub index: String,
    pub installed: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Marketplace {
    pub entries: Vec<IndexEntry>,
    pub problems: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalCard {
    pub name: String,
    pub version: String,
    pub description: String,
    pub author: String,
    pub asks: Vec<PermissionAsk>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PermissionAsk {
    pub permission: String,
    pub words: String,
    pub granted: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginSetting {
    pub key: String,
    pub kind: String,
    pub description: String,
    pub value: Option<String>,
    pub default: Option<String>,
    pub secret: bool,
    pub min: Option<String>,
    pub max: Option<String>,
    pub choices: Vec<String>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum InstallFrom {
    Github(String),
    Url(String),
    Upload(Vec<u8>),
    Market(String),
}

impl fmt::Debug for InstallFrom {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Github(repo) => f.debug_tuple("Github").field(repo).finish(),
            Self::Url(url) => f.debug_tuple("Url").field(url).finish(),
            Self::Upload(bytes) => f.debug_tuple("Upload").field(&bytes.len()).finish(),
            Self::Market(id) => f.debug_tuple("Market").field(id).finish(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum PluginError {
    #[error("{0}")]
    Refused(String),
    #[error("the source holds several plugins: {}", .0.join(", "))]
    Choose(Vec<String>),
    #[error("{0}")]
    Failed(String),
}

#[async_trait]
pub trait Plugins: Send + Sync + fmt::Debug {
    async fn list(&self) -> Vec<InstalledPlugin>;
    async fn marketplace(&self, refresh: bool) -> Result<Marketplace, PluginError>;
    async fn install(&self, from: InstallFrom, pick: Option<String>) -> Result<ApprovalCard, PluginError>;
    async fn card(&self, name: &str) -> Result<ApprovalCard, PluginError>;
    async fn approve(&self, name: &str) -> Result<(), PluginError>;
    async fn enable(&self, name: &str) -> Result<(), PluginError>;
    async fn disable(&self, name: &str) -> Result<(), PluginError>;
    async fn update(&self, name: &str) -> Result<ApprovalCard, PluginError>;
    async fn uninstall(&self, name: &str) -> Result<(), PluginError>;
    async fn settings(&self, name: &str) -> Result<Vec<PluginSetting>, PluginError>;
    async fn set_setting(&self, name: &str, key: &str, value: Option<String>) -> Result<(), PluginError>;
}
