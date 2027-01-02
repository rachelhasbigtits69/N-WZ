//! Turns ffprobe's JSON into `MediaInfo`. `parse`: `None` without a `format` section; `tag`: a non-empty tag in any
//! letter case.

use std::collections::BTreeMap;
use std::time::Duration;

use rmlx_types::{MediaInfo, MediaStream, StreamKind};
use serde::Deserialize;

#[derive(Deserialize)]
struct Output {
    #[serde(default)]
    streams: Vec<Stream>,
    format: Option<Format>,
}

#[derive(Deserialize)]
struct Stream {
    index: u32,
    #[serde(default)]
    codec_type: String,
    #[serde(default)]
    codec_name: String,
    width: Option<u32>,
    height: Option<u32>,
    #[serde(default)]
    tags: BTreeMap<String, String>,
}

#[derive(Deserialize)]
struct Format {
    duration: Option<String>,
    #[serde(default)]
    tags: BTreeMap<String, String>,
}

pub(super) fn parse(json: &str) -> Option<MediaInfo> {
    let output: Output = serde_json::from_str(json).ok()?;
    let format = output.format?;
    let secs = format.duration.and_then(|d| d.trim().parse::<f64>().ok()).map_or(0.0, f64::round_ties_even);
    let duration = (secs.is_finite() && secs >= 1.0).then(|| Duration::from_secs(secs as u64));
    let first_video = output.streams.iter().find(|s| s.codec_type == "video");
    let streams = output
        .streams
        .iter()
        .filter_map(|s| {
            let kind = match s.codec_type.as_str() {
                "video" => StreamKind::Video,
                "audio" => StreamKind::Audio,
                "subtitle" => StreamKind::Subtitle,
                _ => return None,
            };
            let language = tag(&s.tags, "language");
            Some(MediaStream { index: s.index, kind, codec: s.codec_name.to_lowercase(), language })
        })
        .collect();
    Some(MediaInfo {
        duration,
        streams,
        image: false,
        width: first_video.and_then(|s| s.width),
        height: first_video.and_then(|s| s.height),
        title: tag(&format.tags, "title"),
        artist: tag(&format.tags, "artist"),
    })
}

fn tag(tags: &BTreeMap<String, String>, name: &str) -> Option<String> {
    tags.iter().find(|(k, v)| k.eq_ignore_ascii_case(name) && !v.is_empty()).map(|(_, v)| v.clone())
}

#[cfg(test)]
mod tests {
    use rmlx_types::StreamKind;

    use super::parse;

    #[test]
    fn recorded_ffprobe_output_reads_as_wzmlx_reads_it() {
        let json = r#"{"streams": [
            {"index": 0, "codec_type": "video", "codec_name": "h264", "width": 1920, "height": 1080},
            {"index": 1, "codec_type": "audio", "codec_name": "aac", "tags": {"language": "eng"}},
            {"index": 2, "codec_type": "audio", "codec_name": "ac3", "tags": {"language": "hin"}},
            {"index": 3, "codec_type": "subtitle", "codec_name": "subrip", "tags": {"language": "eng"}},
            {"index": 4, "codec_type": "attachment"}],
            "format": {"duration": "2.500000", "tags": {"ARTIST": "", "Artist": "A", "TITLE": "T"}}}"#;
        let info = parse(json).unwrap();
        assert_eq!(info.duration.map(|d| d.as_secs()), Some(2), "half to even");
        assert_eq!(
            info.streams.iter().map(|s| (s.index, s.kind)).collect::<Vec<_>>(),
            [(0, StreamKind::Video), (1, StreamKind::Audio), (2, StreamKind::Audio), (3, StreamKind::Subtitle)]
        );
        assert_eq!(info.streams[2].language.as_deref(), Some("hin"));
        assert_eq!((info.width, info.artist.as_deref(), info.title.as_deref()), (Some(1920), Some("A"), Some("T")));
        assert!(parse(r#"{"streams": []}"#).is_none() && parse("not json").is_none());
    }
}
