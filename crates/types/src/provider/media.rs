//! Media seams. `Prober`, `Thumbnailer`, `Transcoder`: probe, thumbnail and run ffmpeg jobs; `MediaInfo`: `is_video`
//! ignores cover art, `is_audio`; `MediaJob`, `ThumbRequest`, `LeechMedia`: job and upload details.

use std::path::{Path, PathBuf};
use std::time::Duration;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::provider::Provider;
use crate::provider::ctx::{TaskCtx, TaskError};
use crate::task::files::{FileEntry, FileKind, FileSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum StreamKind {
    Video,
    Audio,
    Subtitle,
    Image,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaStream {
    pub index: u32,
    pub kind: StreamKind,
    pub codec: String,
    pub language: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaInfo {
    pub duration: Option<Duration>,
    pub streams: Vec<MediaStream>,
    pub image: bool,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub title: Option<String>,
    pub artist: Option<String>,
}

const COVER_CODECS: [&str; 3] = ["mjpeg", "png", "bmp"];

impl MediaInfo {
    #[must_use]
    pub fn is_video(&self) -> bool {
        self.streams
            .iter()
            .any(|s| s.kind == StreamKind::Video && !COVER_CODECS.iter().any(|c| s.codec.eq_ignore_ascii_case(c)))
    }

    #[must_use]
    pub fn is_audio(&self) -> bool {
        self.streams.iter().any(|s| s.kind == StreamKind::Audio)
    }
}

#[async_trait]
pub trait Prober: Provider {
    async fn probe(&self, file: &Path) -> Result<MediaInfo, TaskError>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ThumbKind {
    MidFrame,
    Cover,
    Grid { cols: u32, rows: u32 },
    Image,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThumbRequest {
    pub user: Option<String>,
    pub layout: Option<String>,
    pub as_doc: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum LeechKind {
    Document,
    Video,
    Audio,
    Photo,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LeechMedia {
    pub kind: LeechKind,
    pub duration: Option<Duration>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub performer: Option<String>,
    pub title: Option<String>,
    pub thumbnail: Option<PathBuf>,
}

#[async_trait]
pub trait Thumbnailer: Provider {
    async fn thumbnail(&self, file: &Path, kind: ThumbKind, ctx: &TaskCtx) -> Result<PathBuf, TaskError>;
    async fn screenshots(&self, file: &Path, count: u32, ctx: &TaskCtx) -> Result<Vec<PathBuf>, TaskError>;
    async fn leech_thumb(
        &self,
        file: &FileEntry,
        request: &ThumbRequest,
        ctx: &TaskCtx,
    ) -> Result<LeechMedia, TaskError>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MediaJob {
    Convert { kind: FileKind, ext: String },
    Sample { seconds: u32, part: u32 },
    VideoSplit { part_size: u64, max_size: u64 },
    Metadata { video: Option<String>, audio: Option<String>, subtitle: Option<String>, global: Option<String> },
    Custom { argv: Vec<String>, delete_input: bool },
}

#[async_trait]
pub trait Transcoder: Provider {
    async fn run(&self, job: &MediaJob, file: &FileEntry, ctx: &TaskCtx) -> Result<FileSet, TaskError>;
}

#[cfg(test)]
mod tests {
    use super::{MediaInfo, MediaStream, StreamKind};

    fn stream(kind: StreamKind, codec: &str) -> MediaStream {
        MediaStream { index: 0, kind, codec: codec.into(), language: None }
    }

    #[test]
    fn cover_art_is_no_video_and_any_audio_stream_is_audio() {
        let cover = MediaInfo { streams: vec![stream(StreamKind::Video, "MJPEG")], ..MediaInfo::default() };
        assert!(!cover.is_video());
        let song = MediaInfo {
            streams: vec![stream(StreamKind::Video, "png"), stream(StreamKind::Audio, "flac")],
            ..MediaInfo::default()
        };
        assert!(song.is_audio() && !song.is_video());
        let film = MediaInfo { streams: vec![stream(StreamKind::Video, "h264")], ..MediaInfo::default() };
        assert!(film.is_video() && !film.is_audio());
    }
}
