//! Seams the web reads through. `Streamer`: Telegram files by byte range; `StreamProbe`: tracks and subtitles;
//! `DaemonUi`: a daemon's own web UI and secret login headers.

use std::net::SocketAddr;
use std::ops::Range;

use async_trait::async_trait;
use bytes::Bytes;
use futures_core::stream::BoxStream;
use serde::Serialize;
use thiserror::Error;

use crate::provider::ctx::TaskError;
use crate::provider::upload::MsgRef;
use crate::secret::Secret;

pub type ByteStream = BoxStream<'static, Result<Bytes, StreamError>>;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum StreamError {
    #[error("the file is gone")]
    Gone,
    #[error("no client can read it")]
    NoClient,
    #[error("{0}")]
    Failed(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamMedia {
    pub name: String,
    pub size: u64,
    pub mime: String,
    pub unique_id: String,
    pub duration: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Profile {
    Playback,
    Bulk,
    Probe,
}

#[async_trait]
pub trait Streamer: Send + Sync {
    async fn media(&self, message: MsgRef) -> Result<StreamMedia, StreamError>;
    async fn read(&self, message: MsgRef, range: Range<u64>, profile: Profile) -> Result<ByteStream, StreamError>;
    async fn poster(&self, message: MsgRef) -> Result<Bytes, StreamError>;
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Track {
    pub index: u32,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub codec: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Tracks {
    pub audio: Vec<Track>,
    pub subtitle: Vec<Track>,
}

#[async_trait]
pub trait StreamProbe: Send + Sync {
    async fn tracks(&self, head: Bytes) -> Result<Tracks, StreamError>;
    async fn subtitles(
        &self,
        input: ByteStream,
        index: u32,
    ) -> Result<BoxStream<'static, Result<String, StreamError>>, StreamError>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Upstream {
    pub addr: SocketAddr,
    pub headers: Vec<(String, Secret)>,
}

#[async_trait]
pub trait DaemonUi: Send + Sync {
    fn name(&self) -> &str;
    async fn upstream(&self) -> Result<Upstream, TaskError>;
}
