//! Stored owner and user files as providers reach them. `StoredFile`, `FileScope`: which file, whose; `TaskFiles`:
//! `copy_in` to the task folder, never the cache itself; `StoredLookup`: existence checks; `NoFiles`: nothing stored.

use std::path::PathBuf;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::provider::ctx::TaskError;
use crate::task::options::OptionValue;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum StoredFile {
    TokenPickle,
    RcloneConf,
    Accounts,
    Cookies,
    Netrc,
    Thumbnail,
}

impl StoredFile {
    pub const ALL: [Self; 6] =
        [Self::TokenPickle, Self::RcloneConf, Self::Accounts, Self::Cookies, Self::Netrc, Self::Thumbnail];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum FileScope {
    Own,
    Bot,
    OwnThenBot,
}

#[async_trait]
pub trait TaskFiles: Send + Sync {
    async fn copy_in(&self, file: StoredFile, scope: FileScope) -> Result<Option<PathBuf>, TaskError>;
}

#[async_trait]
pub trait StoredLookup: Send + Sync {
    async fn exists(&self, file: StoredFile, scope: FileScope) -> Result<bool, TaskError>;

    fn own_value(&self, _key: &str) -> Option<OptionValue> {
        None
    }
}

#[derive(Debug, Clone, Copy)]
pub struct NoFiles;

#[async_trait]
impl TaskFiles for NoFiles {
    async fn copy_in(&self, _: StoredFile, _: FileScope) -> Result<Option<PathBuf>, TaskError> {
        Ok(None)
    }
}

#[async_trait]
impl StoredLookup for NoFiles {
    async fn exists(&self, _: StoredFile, _: FileScope) -> Result<bool, TaskError> {
        Ok(false)
    }
}
