//! Fakes for the web seams. `FakeStreamer`: serves files by range; `FakeStreamProbe`: tracks and subtitles;
//! `FakeDaemonUi`: a daemon web UI.

use std::collections::HashMap;
use std::ops::Range;

use async_trait::async_trait;
use bytes::Bytes;
use futures_util::StreamExt as _;
use futures_util::stream::{BoxStream, iter};
use rmlx_types::{
    ByteStream, DaemonUi, MsgRef, Profile, StreamError, StreamMedia, StreamProbe, Streamer, TaskError, Tracks, Upstream,
};

#[derive(Debug, Default)]
pub struct FakeStreamer {
    files: HashMap<MsgRef, (StreamMedia, Bytes)>,
}

impl FakeStreamer {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn with(mut self, message: MsgRef, name: &str, mime: &str, bytes: impl Into<Bytes>) -> Self {
        let bytes = bytes.into();
        let media = StreamMedia {
            name: name.into(),
            size: bytes.len() as u64,
            mime: mime.into(),
            unique_id: format!("u{}", message.message),
            duration: None,
        };
        self.files.insert(message, (media, bytes));
        self
    }
}

#[async_trait]
impl Streamer for FakeStreamer {
    async fn media(&self, message: MsgRef) -> Result<StreamMedia, StreamError> {
        self.files.get(&message).map(|(media, _)| media.clone()).ok_or(StreamError::Gone)
    }

    async fn read(&self, message: MsgRef, range: Range<u64>, _: Profile) -> Result<ByteStream, StreamError> {
        let bytes = self.files.get(&message).ok_or(StreamError::Gone)?.1.clone();
        let len = bytes.len() as u64;
        let start = range.start.min(len);
        let end = range.end.min(len).max(start);
        let wanted = bytes.slice(start as usize..end as usize);
        let pieces = (0..wanted.len()).step_by(4096).map(move |i| Ok(wanted.slice(i..(i + 4096).min(wanted.len()))));
        Ok(iter(pieces).boxed())
    }

    async fn poster(&self, _: MsgRef) -> Result<Bytes, StreamError> {
        Err(StreamError::Gone)
    }
}

#[derive(Debug, Default)]
pub struct FakeStreamProbe {
    pub tracks: Tracks,
    pub vtt: Vec<String>,
}

#[async_trait]
impl StreamProbe for FakeStreamProbe {
    async fn tracks(&self, _: Bytes) -> Result<Tracks, StreamError> {
        Ok(self.tracks.clone())
    }

    async fn subtitles(
        &self,
        _: ByteStream,
        _: u32,
    ) -> Result<BoxStream<'static, Result<String, StreamError>>, StreamError> {
        let vtt = self.vtt.clone();
        Ok(iter(vtt.into_iter().map(Ok)).boxed())
    }
}

#[derive(Debug)]
pub struct FakeDaemonUi {
    pub name: String,
    pub upstream: Upstream,
}

#[async_trait]
impl DaemonUi for FakeDaemonUi {
    fn name(&self) -> &str {
        &self.name
    }

    async fn upstream(&self) -> Result<Upstream, TaskError> {
        Ok(self.upstream.clone())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use bytes::Bytes;
    use futures_util::StreamExt;
    use rmlx_types::{MsgRef, Profile, Streamer};

    use super::FakeStreamer;

    #[tokio::test]
    async fn a_fake_streamer_read_through_the_trait_gives_its_bytes() {
        let message = MsgRef { chat: -100, message: 7 };
        let bytes: Bytes = (0..10_000).map(|i| (i % 251) as u8).collect();
        let streamer: Arc<dyn Streamer> =
            Arc::new(FakeStreamer::new().with(message, "a.mkv", "video/x-matroska", bytes.clone()));
        let mut got = Vec::with_capacity(4000);
        let mut stream = streamer.read(message, 1000..5000, Profile::Bulk).await.unwrap();
        while let Some(piece) = stream.next().await {
            got.extend_from_slice(&piece.unwrap());
        }
        assert_eq!(got, &bytes[1000..5000]);
    }
}
