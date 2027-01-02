//! The `Prober`: ffprobe plus magic bytes. `probe` returns media info; archives, volumes and text are never media,
//! images are never video, and a failed probe of a file that looks like video still counts as video.

mod json;
mod kind;

use std::path::Path;
use std::sync::Arc;

use async_trait::async_trait;
use rmlx_tools::Host;
use rmlx_types::{MediaInfo, MediaStream, Prober, Provider, StreamKind, TaskError};

use crate::ffmpeg::Ffmpeg;

pub(crate) fn prober(host: &Host) -> Arc<dyn Prober> {
    Arc::new(Probe { ffmpeg: Ffmpeg::new(host) })
}

#[derive(Debug)]
pub(crate) struct Probe {
    pub(crate) ffmpeg: Ffmpeg,
}

impl Provider for Probe {
    fn id(&self) -> &str {
        "media"
    }

    fn requires(&self) -> &[&str] {
        &["ffprobe"]
    }
}

#[async_trait]
impl Prober for Probe {
    async fn probe(&self, file: &Path) -> Result<MediaInfo, TaskError> {
        tokio::fs::metadata(file).await.map_err(|e| TaskError::failed("media.probe_failed", e.to_string()))?;
        if kind::archive_like(file) {
            return Ok(MediaInfo::default());
        }
        let magic = infer::get_from_path(file).ok().flatten();
        let image = magic.is_some_and(|m| m.matcher_type() == infer::MatcherType::Image);
        if !image && magic.is_none() && kind::text(file) {
            return Ok(MediaInfo::default());
        }
        let Some(mut info) = self.ffmpeg.probe(file).await?.as_deref().and_then(json::parse) else {
            let video = magic.is_some_and(|m| m.mime_type().starts_with("video"));
            let streams =
                video.then(|| MediaStream { index: 0, kind: StreamKind::Video, codec: String::new(), language: None });
            return Ok(MediaInfo { image, streams: streams.into_iter().collect(), ..MediaInfo::default() });
        };
        if image {
            info.image = true;
            info.streams.iter_mut().filter(|s| s.kind == StreamKind::Video).for_each(|s| s.kind = StreamKind::Image);
        }
        Ok(info)
    }
}
