//! Archive seams. `Extractor`: unpacks within a byte limit; `Compressor`: packs, optionally in volumes; `ExtractJob`,
//! `CompressJob`, `ArchiveFormat`.

use std::path::PathBuf;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::provider::ctx::{TaskCtx, TaskError};
use crate::provider::{Accept, Provider};
use crate::secret::Secret;
use crate::task::files::{FileEntry, FileSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ArchiveFormat {
    Zip,
    SevenZ,
    Tar,
    TarGz,
    TarXz,
    TarZst,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractJob {
    pub archive: FileEntry,
    pub into: PathBuf,
    pub password: Option<Secret>,
    pub limit: Option<u64>,
}

#[async_trait]
pub trait Extractor: Provider {
    fn handles(&self, file: &FileEntry) -> Accept;
    async fn extract(&self, job: &ExtractJob, ctx: &TaskCtx) -> Result<FileSet, TaskError>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompressJob {
    pub files: FileSet,
    pub source: PathBuf,
    pub output: PathBuf,
    pub format: ArchiveFormat,
    pub password: Option<Secret>,
    pub volume_size: Option<u64>,
}

#[async_trait]
pub trait Compressor: Provider {
    fn formats(&self) -> &[ArchiveFormat];
    async fn compress(&self, job: CompressJob, ctx: &TaskCtx) -> Result<FileSet, TaskError>;
}
