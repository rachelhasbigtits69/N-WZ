//! Builds the ffmpeg command that writes metadata tags. `streams`: parses ffprobe's streams of every type; `args`:
//! copies all streams, drops old tags, keeps languages and applies the templates.

use std::collections::BTreeMap;
use std::ffi::OsString;

use serde::Deserialize;

use super::template::{Template, Vars};

#[derive(Debug, Deserialize)]
pub(super) struct Stream {
    index: u32,
    #[serde(default)]
    codec_type: String,
    #[serde(default)]
    tags: BTreeMap<String, String>,
}

#[derive(Deserialize)]
struct Output {
    #[serde(default)]
    streams: Vec<Stream>,
}

pub(super) fn streams(json: &str) -> Vec<Stream> {
    serde_json::from_str::<Output>(json).map(|o| o.streams).unwrap_or_default()
}

impl Stream {
    pub(super) fn language(&self) -> &str {
        self.tags.get("language").map_or("unknown", String::as_str)
    }

    pub(super) fn is(&self, kind: &str) -> bool {
        self.codec_type.eq_ignore_ascii_case(kind)
    }
}

#[derive(Debug, Default)]
pub(super) struct Templates {
    pub video: Template,
    pub audio: Template,
    pub subtitle: Template,
    pub global: Template,
}

pub(super) fn args(streams: &[Stream], templates: &Templates, vars: &Vars) -> Vec<OsString> {
    let (mut maps, mut tags) = (Vec::new(), Vec::new());
    let mut counts = [0u32; 3];
    let video = vars.apply(&templates.video);
    for stream in streams {
        maps.extend(["-map".to_owned(), format!("0:{}", stream.index)]);
        let (slot, letter, own) = match stream.codec_type.as_str() {
            "video" => (0, 'v', video.clone()),
            "audio" => (1, 'a', vars.for_stream("audiolang", stream.language()).apply(&templates.audio)),
            "subtitle" => (2, 's', vars.for_stream("sublang", stream.language()).apply(&templates.subtitle)),
            _ => {
                maps.extend([format!("-c:{}", stream.index), "copy".to_owned()]);
                continue;
            }
        };
        let n = counts[slot];
        counts[slot] += 1;
        maps.extend([format!("-c:{letter}:{n}"), "copy".to_owned()]);
        let spec = format!("-metadata:s:{letter}:{n}");
        if let Some(language) = stream.tags.get("language") {
            tags.extend([spec.clone(), format!("language={language}")]);
        }
        for (key, value) in own {
            tags.extend([spec.clone(), format!("{key}={value}")]);
        }
    }
    let global =
        vars.apply(&templates.global).into_iter().flat_map(|(k, v)| ["-metadata".to_owned(), format!("{k}={v}")]);
    maps.into_iter()
        .chain(["-map_metadata".to_owned(), "-1".to_owned()])
        .chain(tags)
        .chain(global)
        .map(OsString::from)
        .collect()
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{Templates, Vars, args, streams};
    use crate::transcode::metadata::template::parse;

    const MKV: &str = r#"{"streams": [
        {"index": 0, "codec_type": "video"},
        {"index": 1, "codec_type": "audio", "tags": {"language": "eng"}},
        {"index": 2, "codec_type": "audio", "tags": {"language": "hin"}},
        {"index": 3, "codec_type": "subtitle", "tags": {"language": "eng"}},
        {"index": 4, "codec_type": "attachment"}]}"#;

    fn line(templates: &Templates) -> String {
        let streams = streams(MKV);
        let audio: Vec<_> = streams.iter().filter(|s| s.is("audio")).map(|s| s.language().to_owned()).collect();
        let subs: Vec<_> = streams.iter().filter(|s| s.is("subtitle")).map(|s| s.language().to_owned()).collect();
        let vars = Vars::new(Path::new("Film.2020.mkv"), &audio, &subs);
        args(&streams, templates, &vars).iter().map(|a| a.to_string_lossy().into_owned()).collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn every_stream_is_copied_and_tagged_by_its_kind() {
        let templates = Templates {
            video: parse("title={basename}"),
            audio: parse("title={audiolang}"),
            global: parse("title={filename}|year={year}"),
            ..Templates::default()
        };
        assert_eq!(
            line(&templates),
            "-map 0:0 -c:v:0 copy -map 0:1 -c:a:0 copy -map 0:2 -c:a:1 copy -map 0:3 -c:s:0 copy -map 0:4 -c:4 copy \
             -map_metadata -1 -metadata:s:v:0 title=Film.2020 -metadata:s:a:0 language=eng -metadata:s:a:0 title=English \
             -metadata:s:a:1 language=hin -metadata:s:a:1 title=Hindi -metadata:s:s:0 language=eng \
             -metadata title=Film.2020.mkv -metadata year=2020"
        );
    }

    #[test]
    fn a_subtitle_template_alone_tags_subtitles() {
        let templates = Templates { subtitle: parse("title={sublang} subs"), ..Templates::default() };
        assert!(line(&templates).ends_with(
            "-map_metadata -1 -metadata:s:a:0 language=eng -metadata:s:a:1 language=hin \
             -metadata:s:s:0 language=eng -metadata:s:s:0 title=English subs"
        ));
    }
}
