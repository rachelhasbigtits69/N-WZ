//! The `media` provider: ffmpeg and ffprobe for every media step. `prober`, `thumbnailer`, `transcoder`,
//! `stream_probe`: build each service; `steps`: screenshots, then `-ff`, metadata, convert, sample video and split.

mod ffmpeg;
mod probe;
mod stream;
mod thumbs;
mod transcode;

use std::sync::Arc;

use rmlx_tools::Host;
use rmlx_types::{Prober, Step, StreamProbe, Thumbnailer, Transcoder};

#[must_use]
pub fn prober(host: &Host) -> Arc<dyn Prober> {
    probe::prober(host)
}

#[must_use]
pub fn thumbnailer(host: &Host, prober: Arc<dyn Prober>) -> Arc<dyn Thumbnailer> {
    thumbs::thumbnailer(host, prober)
}

#[must_use]
pub fn transcoder(host: &Host, prober: Arc<dyn Prober>) -> Arc<dyn Transcoder> {
    transcode::transcoder(host, prober)
}

#[must_use]
pub fn stream_probe(host: &Host) -> Arc<dyn StreamProbe> {
    stream::stream_probe(host)
}

#[must_use]
pub fn steps(
    prober: &Arc<dyn Prober>,
    thumbnailer: &Arc<dyn Thumbnailer>,
    transcoder: &Arc<dyn Transcoder>,
) -> Vec<Arc<dyn Step>> {
    let mut steps = thumbs::steps(prober, thumbnailer);
    steps.extend(transcode::steps(prober, transcoder));
    steps
}
