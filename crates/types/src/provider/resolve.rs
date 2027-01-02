//! Resolvers turn links, magnets or torrent files into downloadable sources. `Resolver`: `accepts`, `resolve`,
//! `release` after a failed download; `Resolution`, `Resolved`, `DirectFile`.

use async_trait::async_trait;

use super::{Accept, Provider, TaskCtx, TaskError};
use crate::secret::Secret;
use crate::task::spec::Source;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirectFile {
    pub url: Secret,
    pub headers: Vec<(String, Secret)>,
    pub name: Option<String>,
    pub size: Option<u64>,
    pub path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resolved {
    Direct(Vec<DirectFile>),
    Magnet(String),
    Torrent(Vec<u8>),
    Nzb(Vec<u8>),
    Folder(Vec<Secret>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolution {
    pub resolved: Resolved,
    pub release: Option<String>,
}

impl From<Resolved> for Resolution {
    fn from(resolved: Resolved) -> Self {
        Self { resolved, release: None }
    }
}

#[async_trait]
pub trait Resolver: Provider {
    fn accepts(&self, source: &Source) -> Accept;
    async fn resolve(&self, source: &Source, ctx: &TaskCtx) -> Result<Resolution, TaskError>;
    async fn release(&self, _handle: &str) {}
}
