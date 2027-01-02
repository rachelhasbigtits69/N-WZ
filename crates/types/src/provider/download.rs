//! Downloader inputs and outputs. `DownloadJob`, `Downloaded`; `Authority`: what a task may borrow, obeyed without
//! checking roles; `Start`: queue slot gate; `Room`: disk space claims; `TgReaders`: clients allowed to read,
//! `BotReads`: which chats the bot itself reads for the task's owner; `Seeder`: keeps torrents live; `More`: remaining
//! files of an oversized torrent, `Left`: which ones, as a restart finds them again; `CHANGED`: the torrent isn't the
//! one `Left` is about.

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

use crate::ids::{ChatRef, UserId};
use crate::provider::ctx::{TaskCtx, TaskError};
use crate::schema::Role;
use crate::task::files::FileSet;
use crate::task::options::TaskOptions;
use crate::task::spec::{Destination, EngineHint, Source, TaskSpec, TgTarget};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum BotReads {
    #[default]
    Public,
    Member(i64),
    Any,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TgReaders {
    pub bot: BotReads,
    pub bot_session: bool,
    pub own_session: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Authority {
    pub telegram: TgReaders,
    pub owner_cloud: bool,
}

impl Authority {
    pub const ALL: Self =
        Self { telegram: TgReaders { bot: BotReads::Any, bot_session: true, own_session: true }, owner_cloud: true };
}

#[derive(Debug, Clone, Default)]
pub struct Start(CancellationToken);

impl Start {
    #[must_use]
    pub fn open() -> Self {
        let start = Self::default();
        start.0.cancel();
        start
    }

    pub fn release(&self) {
        self.0.cancel();
    }

    #[must_use]
    pub fn is_open(&self) -> bool {
        self.0.is_cancelled()
    }

    pub async fn wait(&self, ctx: &TaskCtx) -> Result<(), TaskError> {
        if self.is_open() {
            return Ok(());
        }
        ctx.cancel.run_until_cancelled(self.0.cancelled()).await.ok_or(TaskError::Cancelled)
    }
}

#[async_trait]
pub trait Room: fmt::Debug + Send + Sync {
    async fn claim(&self, take: &mut (dyn FnMut(u64) -> bool + Send)) -> Result<Option<u64>, TaskError>;
    async fn free(&self) -> u64;
}

pub const HAND_OVER: &str = "torrent.hand_over";
pub const CHANGED: &str = "torrent.changed";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Left {
    pub torrent: String,
    pub files: Vec<usize>,
    pub total: u64,
    pub count: usize,
}

#[derive(Debug, Clone)]
pub struct DownloadJob {
    pub source: Source,
    pub hint: EngineHint,
    pub opts: TaskOptions,
    pub owner: UserId,
    pub role: Role,
    pub authority: Authority,
    pub start: Start,
    pub upload_chat: Option<ChatRef>,
    pub room: Option<Arc<dyn Room>>,
    pub left: Option<Left>,
}

impl DownloadJob {
    pub async fn fits(&self, size: u64) -> Result<(), TaskError> {
        match &self.room {
            Some(room) if size > room.free().await => {
                Err(TaskError::failed(HAND_OVER, format!("{size} bytes don't fit")))
            }
            _ => Ok(()),
        }
    }
}

impl DownloadJob {
    #[must_use]
    pub fn new(spec: &TaskSpec, role: Role, authority: Authority) -> Self {
        Self {
            source: spec.source.clone(),
            hint: spec.engine.clone(),
            opts: spec.opts.clone(),
            owner: spec.owner,
            role,
            authority,
            start: Start::open(),
            upload_chat: match &spec.dest {
                Destination::Telegram { chat: Some(TgTarget::Chat(chat)), .. } => Some(*chat),
                _ => None,
            },
            room: None,
            left: None,
        }
    }

    #[must_use]
    pub fn owner(source: Source) -> Self {
        Self {
            source,
            hint: EngineHint::Auto,
            opts: TaskOptions::default(),
            owner: UserId(0),
            role: Role::Owner,
            authority: Authority::ALL,
            start: Start::open(),
            upload_chat: None,
            room: None,
            left: None,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct SeedLimits {
    pub ratio: Option<f64>,
    pub time: Option<Duration>,
}

#[async_trait]
pub trait Seeder: Send + Sync {
    async fn seed(self: Box<Self>, limits: SeedLimits, ctx: &TaskCtx) -> Result<(), TaskError>;
}

#[async_trait]
pub trait More: Send {
    fn left(&self) -> Left;
    async fn next(self: Box<Self>, ctx: &TaskCtx) -> Result<Downloaded, TaskError>;
}

pub struct Downloaded {
    pub files: FileSet,
    pub seed: Option<Box<dyn Seeder>>,
    pub more: Option<Box<dyn More>>,
}

impl fmt::Debug for Downloaded {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Downloaded")
            .field("files", &self.files)
            .field("seed", &self.seed.is_some())
            .field("more", &self.more.is_some())
            .finish()
    }
}

impl From<FileSet> for Downloaded {
    fn from(files: FileSet) -> Self {
        Self { files, seed: None, more: None }
    }
}
