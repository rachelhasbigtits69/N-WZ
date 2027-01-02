//! Stream link records. `Stream`: keyed by link token, imported tokens keep working; `Poster`: poster choice;
//! `Playlist`: ordered tokens for split videos; `StreamIndex`: reuses a plain message link's token.

use rmlx_types::MsgRef;
use serde::{Deserialize, Serialize};

use super::Record;
use crate::Collection;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stream {
    pub token: String,
    pub message: MsgRef,
    pub expires: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub poster: Option<Poster>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub playlist: Option<(String, u32)>,
}

impl Record for Stream {
    const COLLECTION: Collection = Collection::Streams;
    fn key(&self) -> String {
        self.token.clone()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Poster {
    Url(String),
    Message(MsgRef),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Playlist {
    pub token: String,
    pub streams: Vec<String>,
    pub expires: u64,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub merged: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub durations: Vec<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub trims: Vec<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub poster: Option<Poster>,
}

impl Record for Playlist {
    const COLLECTION: Collection = Collection::Playlists;
    fn key(&self) -> String {
        self.token.clone()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StreamIndex {
    pub message: MsgRef,
    pub token: String,
}

impl StreamIndex {
    #[must_use]
    pub fn key_of(message: MsgRef) -> String {
        format!("{}:{}", message.chat, message.message)
    }
}

impl Record for StreamIndex {
    const COLLECTION: Collection = Collection::StreamIndex;
    fn key(&self) -> String {
        Self::key_of(self.message)
    }
}
