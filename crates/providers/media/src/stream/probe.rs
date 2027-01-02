//! Turns ffprobe's stream JSON of a file head into `Tracks`. `tracks`: empty on bad JSON, bitmap subtitles left out
//! but still numbered; `title`: each track's label; `tag`: a tag in any case.

use std::collections::BTreeMap;

use rmlx_types::{Track, Tracks};
use serde::Deserialize;

const LANG: &[(&str, &str)] = &[
    ("eng", "English"),
    ("jpn", "Japanese"),
    ("spa", "Spanish"),
    ("fre", "French"),
    ("fra", "French"),
    ("ger", "German"),
    ("deu", "German"),
    ("ita", "Italian"),
    ("por", "Portuguese"),
    ("rus", "Russian"),
    ("hin", "Hindi"),
    ("tam", "Tamil"),
    ("tel", "Telugu"),
    ("ben", "Bengali"),
    ("kor", "Korean"),
    ("chi", "Chinese"),
    ("zho", "Chinese"),
    ("ara", "Arabic"),
    ("tur", "Turkish"),
    ("pol", "Polish"),
    ("dut", "Dutch"),
    ("nld", "Dutch"),
    ("swe", "Swedish"),
    ("tha", "Thai"),
    ("vie", "Vietnamese"),
    ("ind", "Indonesian"),
    ("mal", "Malayalam"),
    ("kan", "Kannada"),
    ("mar", "Marathi"),
    ("urd", "Urdu"),
    ("fil", "Filipino"),
];

const BITMAP: [&str; 3] = ["dvd_subtitle", "hdmv_pgs_subtitle", "dvb_subtitle"];

#[derive(Deserialize)]
struct Output {
    #[serde(default)]
    streams: Vec<Stream>,
}

#[derive(Deserialize)]
struct Stream {
    #[serde(default)]
    codec_type: String,
    #[serde(default)]
    codec_name: String,
    channels: Option<u32>,
    #[serde(default)]
    tags: BTreeMap<String, String>,
    #[serde(default)]
    disposition: Disposition,
}

#[derive(Deserialize, Default)]
struct Disposition {
    #[serde(default)]
    forced: u8,
}

pub(super) fn tracks(json: &str) -> Tracks {
    let Ok(output) = serde_json::from_str::<Output>(json) else { return Tracks::default() };
    let mut tracks = Tracks::default();
    let mut seats = 0;
    for stream in &output.streams {
        match stream.codec_type.as_str() {
            "audio" => {
                let n = tracks.audio.len();
                tracks.audio.push(Track {
                    index: n as u32,
                    title: title(stream, n),
                    codec: Some(stream.codec_name.to_lowercase()),
                });
            }
            "subtitle" => {
                let seat = seats;
                seats += 1;
                if BITMAP.contains(&stream.codec_name.to_lowercase().as_str()) {
                    continue;
                }
                let kept = tracks.subtitle.len();
                tracks.subtitle.push(Track { index: seat as u32, title: title(stream, kept), codec: None });
            }
            _ => {}
        }
    }
    tracks
}

fn title(stream: &Stream, n: usize) -> String {
    let name = tag(&stream.tags, "title").unwrap_or_default();
    let lang = tag(&stream.tags, "language").unwrap_or_default().to_lowercase();
    let pretty = match LANG.iter().find(|(code, _)| *code == lang) {
        Some((_, name)) => (*name).to_owned(),
        None if !lang.is_empty() && lang != "und" => lang.to_uppercase(),
        None => String::new(),
    };
    let mut parts: Vec<&str> = Vec::new();
    for part in [name.as_str(), pretty.as_str()] {
        if !part.is_empty() && !parts.contains(&part) {
            parts.push(part);
        }
    }
    let mut label = parts.join(" \u{b7} ");
    if label.is_empty() {
        label = format!("Track {}", n + 1);
    }
    let mut extra: Vec<String> = Vec::new();
    let codec = stream.codec_name.to_uppercase();
    if !codec.is_empty() {
        extra.push(codec);
    }
    match stream.channels {
        Some(6) => extra.push("5.1".into()),
        Some(8) => extra.push("7.1".into()),
        Some(2) => extra.push("Stereo".into()),
        _ => {}
    }
    if stream.disposition.forced == 1 {
        extra.push("Forced".into());
    }
    if !extra.is_empty() {
        label.push_str("  (");
        label.push_str(&extra.join(", "));
        label.push(')');
    }
    label
}

fn tag(tags: &BTreeMap<String, String>, name: &str) -> Option<String> {
    tags.iter().find(|(k, v)| k.eq_ignore_ascii_case(name) && !v.is_empty()).map(|(_, v)| v.clone())
}

#[cfg(test)]
mod tests {
    use super::tracks;
    use rmlx_types::Tracks;

    #[test]
    fn a_recorded_probe_titles_tracks_as_wzmlx_does() {
        let json = r#"{"streams": [
            {"codec_type": "video", "codec_name": "h264"},
            {"codec_type": "audio", "codec_name": "aac", "channels": 6,
             "tags": {"title": "Main", "language": "eng"}},
            {"codec_type": "audio", "codec_name": "ac3", "channels": 2,
             "tags": {"LANGUAGE": "jpn"}},
            {"codec_type": "audio", "codec_name": "eac3", "channels": 1},
            {"codec_type": "subtitle", "codec_name": "subrip", "tags": {"language": "eng"},
             "disposition": {"forced": 1}},
            {"codec_type": "subtitle", "codec_name": "hdmv_pgs_subtitle"},
            {"codec_type": "subtitle", "codec_name": "ass", "tags": {"language": "fre"}}]}"#;
        let found = tracks(json);
        let audio: Vec<_> = found.audio.iter().map(|t| (t.index, t.title.as_str(), t.codec.as_deref())).collect();
        assert_eq!(
            audio,
            [
                (0, "Main · English  (AAC, 5.1)", Some("aac")),
                (1, "Japanese  (AC3, Stereo)", Some("ac3")),
                (2, "Track 3  (EAC3)", Some("eac3")),
            ]
        );
        let subtitle: Vec<_> = found.subtitle.iter().map(|t| (t.index, t.title.as_str(), t.codec.clone())).collect();
        assert_eq!(
            subtitle,
            [(0, "English  (SUBRIP, Forced)", None), (2, "French  (ASS)", None),],
            "the PGS track is absent but still uses up a seat"
        );
        assert_eq!(tracks("not json"), Tracks::default());
    }
}
