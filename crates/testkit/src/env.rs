//! Test environment handed to suites. `Env`: fixture server and nested temporary task folder, with `file`, `ctx`,
//! `ctx_asking`; `Defaults`, `NoAnswer`: empty settings and prompts.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use async_trait::async_trait;
use rmlx_types::{
    Answer, AskError, Asker, FileEntry, FileKind, NoFiles, OptionValue, Progress, Prompt, Settings, TaskCtx, TaskId,
};
use tempfile::TempDir;
use tokio_util::sync::CancellationToken;

use crate::server::{FixtureServer, fixture_bytes};

#[derive(Debug)]
pub struct Env {
    pub server: FixtureServer,
    root: TempDir,
}

impl Env {
    pub async fn start() -> io::Result<Self> {
        let root = TempDir::new()?;
        let env = Self { server: FixtureServer::start().await?, root };
        std::fs::create_dir_all(env.folder())?;
        Ok(env)
    }

    #[must_use]
    pub fn folder(&self) -> PathBuf {
        self.root.path().join("data").join("task")
    }

    pub(crate) fn root(&self) -> &Path {
        self.root.path()
    }

    pub fn file(&self, name: &str, n: usize) -> io::Result<FileEntry> {
        std::fs::write(self.folder().join(name), fixture_bytes(n))?;
        Ok(FileEntry::new(name, n as u64, FileKind::Other))
    }

    #[must_use]
    pub fn ctx(&self) -> TaskCtx {
        self.ctx_asking(Arc::new(NoAnswer))
    }

    #[must_use]
    pub fn ctx_asking(&self, asker: Arc<dyn Asker>) -> TaskCtx {
        TaskCtx {
            id: TaskId(1),
            progress: Arc::new(Progress::default()),
            cancel: CancellationToken::new(),
            folder: self.folder(),
            settings: Arc::new(Defaults),
            asker,
            files: Arc::new(NoFiles),
            leech: None,
            media: None,
            prober: None,
            sessions: None,
        }
    }
}

struct Defaults;

impl Settings for Defaults {
    fn get(&self, _: &str) -> Option<OptionValue> {
        None
    }
}

struct NoAnswer;

#[async_trait]
impl Asker for NoAnswer {
    async fn ask(&self, _: TaskId, _: Prompt) -> Result<Answer, AskError> {
        Err(AskError::Timeout)
    }
}
