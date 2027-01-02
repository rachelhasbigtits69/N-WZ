//! The `Sender` seam over VaeGram: every Telegram call the uploader makes, so a fake can stand in. `Sender`: send,
//! photos, album, delete, rights, copy; `Via`: which client; `Outgoing`, `Sent`: a file to send and the result;
//! `Fail`: skip this file or stop for the chat; `retry`: flood waits without limit.

pub(crate) mod media;
mod range;
mod telegram;

use std::future::Future;
use std::path::{Path, PathBuf};

use async_trait::async_trait;
use rmlx_telegram::flood::{self, FloodError};
use rmlx_telegram::lease::Seat;
use rmlx_telegram::room::{Rights, Room};
use rmlx_types::{BotReads, ChatRef, LeechMedia, TaskError};
use tokio_util::sync::CancellationToken;
use vaegram::Error;
use vaegram::types::{PeerRef, Text};

pub(crate) use self::range::{Body, Meter};
pub(crate) use self::telegram::Telegram;

const CHAT_WIDE: [&str; 9] = [
    "CHAT_WRITE_FORBIDDEN",
    "CHAT_ADMIN_REQUIRED",
    "CHAT_RESTRICTED",
    "CHAT_ID_INVALID",
    "CHANNEL_PRIVATE",
    "CHANNEL_INVALID",
    "PEER_ID_INVALID",
    "USER_IS_BLOCKED",
    "USER_BANNED_IN_CHANNEL",
];

#[derive(Debug)]
pub(crate) enum Fail {
    Cancelled,
    File(String),
    Chat(String),
}

impl From<vaegram::Error> for Fail {
    fn from(error: vaegram::Error) -> Self {
        let wide = matches!(error, vaegram::Error::PeerNotFound(_))
            || error.is_unauthorized()
            || CHAT_WIDE.iter().any(|name| error.is(name));
        if wide { Self::Chat(error.to_string()) } else { Self::File(error.to_string()) }
    }
}

impl From<TaskError> for Fail {
    fn from(error: TaskError) -> Self {
        match error {
            TaskError::Cancelled => Self::Cancelled,
            TaskError::Failed { detail, .. } => Self::File(detail),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Via {
    Bot,
    User,
    Helper(Seat),
}

impl Via {
    pub(crate) const fn user(self) -> bool {
        matches!(self, Self::User | Self::Helper(Seat::HelperUser(_) | Seat::User))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Album {
    Videos,
    Documents,
}

#[derive(Debug)]
pub(crate) struct Outgoing<'a> {
    pub(crate) via: Via,
    pub(crate) chat: ChatRef,
    pub(crate) reply: Option<i32>,
    pub(crate) body: &'a Body,
    pub(crate) name: &'a str,
    pub(crate) caption: &'a Text,
    pub(crate) media: &'a LeechMedia,
    pub(crate) thumb: Option<&'a Path>,
    pub(crate) buttons: &'a [Label],
}

pub(crate) type Label = (&'static str, &'static str);

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Sent {
    pub(crate) chat: i64,
    pub(crate) id: i32,
    pub(crate) link: Option<String>,
    pub(crate) album: Option<Album>,
}

#[async_trait]
pub(crate) trait Sender: Send + Sync {
    fn session(&self) -> Option<u64>;
    async fn send(&self, out: &Outgoing<'_>, meter: &Meter) -> Result<Sent, Error>;
    async fn photos(&self, chat: ChatRef, reply: Option<i32>, photos: &[PathBuf]) -> Result<Vec<Sent>, Error>;
    async fn album(&self, via: Via, chat: ChatRef, reply: Option<i32>, ids: &[i32]) -> Result<Vec<Sent>, Error>;
    async fn delete(&self, via: Via, chat: i64, ids: &[i32]) -> Result<(), Error>;
    async fn save_image(&self, from: (PeerRef, BotReads), id: i32, max: u64, to: &Path) -> Result<bool, Error>;
    fn seats(&self) -> Vec<Seat>;
    async fn room(&self, via: Via, chat: &PeerRef) -> Result<Room, Error>;
    async fn rights(&self, via: Via, room: Room, who: Option<i64>) -> Result<Rights, Error>;
    async fn typing(&self, chat: i64) -> Result<(), Error>;
    async fn copy(&self, from: i64, id: i32, to: ChatRef) -> Result<Sent, Error>;
}

pub(crate) async fn retry<T, F: Future<Output = Result<T, Error>>>(call: impl FnMut() -> F) -> Result<T, Error> {
    match flood::retry(&CancellationToken::new(), None, call).await {
        Ok(done) => Ok(done),
        Err(FloodError::Telegram(error)) => Err(error),
        Err(FloodError::Cancelled) => Err(Error::Unexpected("a flood wait was cancelled")),
    }
}
