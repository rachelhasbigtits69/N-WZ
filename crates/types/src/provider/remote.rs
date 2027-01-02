//! Drive, rclone and account seams. `Remote`: count, delete, search, browse; `Account`: details and clearing;
//! `SeedrLinks`: direct links; `RemoteRef`, `Entry`, `Count`. `mtp:` and `mrcc:` use only the caller's own
//! credentials, never the owner's.

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::provider::Provider;
use crate::provider::ctx::{Settings, TaskCtx, TaskError};
use crate::provider::upload::Link;
use crate::schema::Role;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum RemoteRef {
    Drive(String),
    Rclone(String),
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Count {
    pub name: String,
    pub size: u64,
    pub mime: Option<String>,
    pub files: u64,
    pub folders: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub name: String,
    pub id: String,
    pub folder: bool,
    pub size: Option<u64>,
    pub mime: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum EntryKind {
    Files,
    Folders,
    #[default]
    Both,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteQuery {
    pub text: String,
    pub kind: EntryKind,
    pub recursive: bool,
    pub drive: String,
}

#[async_trait]
pub trait Remote: Provider {
    fn accepts(&self, target: &RemoteRef) -> bool;
    async fn count(&self, target: &RemoteRef, ctx: &TaskCtx) -> Result<Count, TaskError>;
    async fn delete(&self, target: &RemoteRef, ctx: &TaskCtx) -> Result<(), TaskError>;
    async fn search(&self, query: &RemoteQuery, ctx: &TaskCtx) -> Result<Vec<Entry>, TaskError>;
    async fn browse(
        &self,
        folder: &RemoteRef,
        kind: EntryKind,
        role: Role,
        ctx: &TaskCtx,
    ) -> Result<Vec<Entry>, TaskError>;
}

#[async_trait]
pub trait Account: Provider {
    async fn details(&self, settings: &dyn Settings) -> Result<Vec<(String, String)>, TaskError>;
    async fn clear(&self, settings: &dyn Settings) -> Result<(u32, u32), TaskError> {
        let _ = settings;
        Err(TaskError::failed("registry.unsupported", format!("{} can't clear its storage", self.id())))
    }
}

#[async_trait]
pub trait SeedrLinks: Send + Sync + std::fmt::Debug {
    async fn links(
        &self,
        link: &str,
        settings: &dyn Settings,
        progress: &(dyn Fn(String) + Send + Sync),
    ) -> Result<Vec<Link>, TaskError>;
}
