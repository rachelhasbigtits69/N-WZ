//! Built-in `torrent` download provider on librqbit: magnets and `.torrent` files, `-s` selection, `-d` seeding,
//! `TORRENT_TIMEOUT`. `Torrent`: one session per process, implements `Downloader` and `TorrentControl` (stats, pause,
//! resume, files, select); `isolated`: offline session for tests.

mod download;
mod names;
mod seed;
mod select;
mod session;
mod stats;

use std::path::PathBuf;
use std::sync::Arc;

use async_trait::async_trait;
use rmlx_tools::Host;
use rmlx_types::{
    Accept, DownloadJob, Downloaded, Downloader, EngineHint, PromptFile, Provider, Source, TaskCtx, TaskError,
    TorrentControl, TorrentStats,
};

use crate::session::{Config, Engine};

#[must_use]
pub fn downloader(host: &Host) -> Arc<dyn Downloader> {
    Arc::new(Torrent::new(host.data.join("torrent")))
}

#[derive(Debug)]
pub struct Torrent {
    engine: Arc<Engine>,
}

impl Torrent {
    #[must_use]
    pub fn new(data: PathBuf) -> Self {
        Self { engine: Arc::new(Engine::new(Config { data, public: true })) }
    }

    #[must_use]
    pub fn isolated(data: PathBuf) -> Self {
        Self { engine: Arc::new(Engine::new(Config { data, public: false })) }
    }
}

impl Provider for Torrent {
    fn id(&self) -> &str {
        "torrent"
    }
}

#[async_trait]
impl Downloader for Torrent {
    fn accepts(&self, source: &Source, _: &EngineHint) -> Accept {
        match source {
            Source::Magnet(_) | Source::TorrentFile(_) => Accept::Yes(1),
            _ => Accept::No,
        }
    }

    async fn download(&self, job: &DownloadJob, ctx: &TaskCtx) -> Result<Downloaded, TaskError> {
        download::download(&self.engine, job, ctx).await
    }

    fn torrent(&self) -> Option<&dyn TorrentControl> {
        Some(self)
    }

    fn adds_stopped(&self) -> bool {
        true
    }
}

#[async_trait]
impl TorrentControl for Torrent {
    async fn stats(&self, ctx: &TaskCtx) -> Result<TorrentStats, TaskError> {
        Ok(ctx.progress.snapshot().detail.torrent.unwrap_or_default())
    }

    async fn pause(&self, ctx: &TaskCtx) -> Result<(), TaskError> {
        self.engine.set_paused(ctx.id, true).await
    }

    async fn resume(&self, ctx: &TaskCtx) -> Result<(), TaskError> {
        self.engine.set_paused(ctx.id, false).await
    }

    async fn files(&self, ctx: &TaskCtx) -> Result<Vec<PromptFile>, TaskError> {
        Ok(match self.engine.find(ctx.id) {
            Some(slot) => select::files(&slot).await,
            None => Vec::new(),
        })
    }

    async fn select(&self, ctx: &TaskCtx, wanted: &[usize]) -> Result<(), TaskError> {
        let slot = self.engine.find(ctx.id).ok_or_else(|| session::failed("the task has no torrent"))?;
        select::select(&self.engine, &slot, ctx, wanted).await
    }
}
