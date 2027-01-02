//! The `StreamProbe` for the web player: tracks of a file's head and subtitles as WebVTT. `tracks`: empty when ffprobe
//! fails, so the caller can retry with a longer head; `subtitles`: converts one track.

mod probe;
mod vtt;

use std::path::PathBuf;
use std::sync::Arc;

use async_trait::async_trait;
use bytes::Bytes;
use futures_util::stream::BoxStream;
use rmlx_tools::Host;
use rmlx_types::{ByteStream, Settings, StreamError, StreamProbe, Tracks};

use crate::ffmpeg::Ffmpeg;

struct Piped {
    ffmpeg: Ffmpeg,
    dir: PathBuf,
    settings: Arc<dyn Settings>,
}

pub(crate) fn stream_probe(host: &Host) -> Arc<dyn StreamProbe> {
    Arc::new(Piped { ffmpeg: Ffmpeg::new(host), dir: host.data.join("stream"), settings: Arc::clone(&host.settings) })
}

#[async_trait]
impl StreamProbe for Piped {
    async fn tracks(&self, head: Bytes) -> Result<Tracks, StreamError> {
        tokio::fs::create_dir_all(&self.dir).await.map_err(|e| StreamError::Failed(e.to_string()))?;
        let json = self
            .ffmpeg
            .probe_bytes(head, &self.dir, &*self.settings)
            .await
            .map_err(|e| StreamError::Failed(e.to_string()))?;
        Ok(json.as_deref().map_or_else(Tracks::default, probe::tracks))
    }

    async fn subtitles(
        &self,
        input: ByteStream,
        index: u32,
    ) -> Result<BoxStream<'static, Result<String, StreamError>>, StreamError> {
        vtt::run(self.ffmpeg.clone(), input, index, self.dir.clone(), Arc::clone(&self.settings)).await
    }
}
