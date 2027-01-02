//! Maps yt-dlp Python API options to command-line flags; keys without one are refused for every role. `flags`,
//! `postprocessor`: translate values. Never add a key that runs programs, reads files or writes outside the task
//! folder.

use crate::task::py_literal::PyValue;

enum Shape {
    Switch(&'static str, Option<&'static str>),
    Value(&'static str, Option<&'static str>),
    Fixed(&'static [&'static str], &'static [&'static str]),
    Headers,
    ExtractorArgs,
    Ranges,
    Postprocessors,
    Provider,
}

use Shape::{ExtractorArgs, Fixed, Headers, Postprocessors, Provider, Ranges, Switch, Value};

const TABLE: &[(&str, Shape)] = &[
    ("age_limit", Value("--age-limit", None)),
    ("allow_multiple_audio_streams", Switch("--audio-multistreams", Some("--no-audio-multistreams"))),
    ("allow_multiple_video_streams", Switch("--video-multistreams", Some("--no-video-multistreams"))),
    ("allow_playlist_files", Switch("--write-playlist-metafiles", Some("--no-write-playlist-metafiles"))),
    ("buffersize", Value("--buffer-size", None)),
    ("check_formats", Switch("--check-all-formats", Some("--no-check-formats"))),
    ("concurrent_fragment_downloads", Value("--concurrent-fragments", None)),
    ("continuedl", Switch("--continue", Some("--no-continue"))),
    ("dateafter", Value("--dateafter", None)),
    ("datebefore", Value("--datebefore", None)),
    ("download_ranges", Ranges),
    ("extract_flat", Switch("--flat-playlist", Some("--no-flat-playlist"))),
    ("extractor_args", ExtractorArgs),
    ("extractor_retries", Value("--extractor-retries", None)),
    ("file_access_retries", Value("--file-access-retries", None)),
    ("format", Provider),
    ("format_sort", Value("--format-sort", Some(","))),
    ("fragment_retries", Value("--fragment-retries", None)),
    ("geo_bypass", Fixed(&["--xff=default"], &["--xff=never"])),
    ("geo_bypass_country", Value("--xff", None)),
    ("geo_verification_proxy", Value("--geo-verification-proxy", None)),
    ("getcomments", Switch("--write-comments", Some("--no-write-comments"))),
    ("hls_use_mpegts", Switch("--hls-use-mpegts", Some("--no-hls-use-mpegts"))),
    ("http_chunk_size", Value("--http-chunk-size", None)),
    ("http_headers", Headers),
    ("ignore_no_formats_error", Switch("--ignore-no-formats-error", Some("--no-ignore-no-formats-error"))),
    ("ignoreerrors", Switch("--ignore-errors", Some("--abort-on-error"))),
    ("impersonate", Value("--impersonate", None)),
    ("keepvideo", Switch("--keep-video", Some("--no-keep-video"))),
    ("lazy_playlist", Switch("--lazy-playlist", Some("--no-lazy-playlist"))),
    ("live_from_start", Switch("--live-from-start", Some("--no-live-from-start"))),
    ("matchtitle", Value("--match-title", None)),
    ("max_filesize", Value("--max-filesize", None)),
    ("max_sleep_interval", Value("--max-sleep-interval", None)),
    ("merge_output_format", Value("--merge-output-format", None)),
    ("min_filesize", Value("--min-filesize", None)),
    ("noplaylist", Switch("--no-playlist", Some("--yes-playlist"))),
    ("nopart", Switch("--no-part", Some("--part"))),
    ("outtmpl", Provider),
    ("overwrites", Switch("--force-overwrites", Some("--no-overwrites"))),
    ("password", Value("--password", None)),
    ("playlist_items", Value("--playlist-items", Some(","))),
    ("playlistend", Value("--playlist-end", None)),
    ("playlistrandom", Switch("--playlist-random", None)),
    ("playlistreverse", Switch("--playlist-reverse", Some("--no-playlist-reverse"))),
    ("playliststart", Value("--playlist-start", None)),
    ("postprocessors", Postprocessors),
    ("prefer_free_formats", Switch("--prefer-free-formats", Some("--no-prefer-free-formats"))),
    ("proxy", Value("--proxy", None)),
    ("ratelimit", Value("--limit-rate", None)),
    ("rejecttitle", Value("--reject-title", None)),
    ("restrictfilenames", Switch("--restrict-filenames", Some("--no-restrict-filenames"))),
    ("retries", Value("--retries", None)),
    ("skip_unavailable_fragments", Switch("--skip-unavailable-fragments", Some("--abort-on-unavailable-fragments"))),
    ("sleep_interval", Value("--sleep-interval", None)),
    ("sleep_interval_requests", Value("--sleep-requests", None)),
    ("sleep_interval_subtitles", Value("--sleep-subtitles", None)),
    ("socket_timeout", Value("--socket-timeout", None)),
    ("source_address", Value("--source-address", None)),
    ("subtitlesformat", Value("--sub-format", None)),
    ("subtitleslangs", Value("--sub-langs", Some(","))),
    ("throttledratelimit", Value("--throttled-rate", None)),
    ("trim_file_name", Value("--trim-filenames", None)),
    ("twofactor", Value("--twofactor", None)),
    ("updatetime", Switch("--mtime", Some("--no-mtime"))),
    ("usenetrc", Switch("--netrc", None)),
    ("username", Value("--username", None)),
    ("videopassword", Value("--video-password", None)),
    ("wait_for_video", Value("--wait-for-video", Some("-"))),
    ("windowsfilenames", Switch("--windows-filenames", Some("--no-windows-filenames"))),
    ("write_all_thumbnails", Switch("--write-all-thumbnails", None)),
    ("writeautomaticsub", Switch("--write-auto-subs", Some("--no-write-auto-subs"))),
    ("writedescription", Switch("--write-description", Some("--no-write-description"))),
    ("writedesktoplink", Switch("--write-desktop-link", None)),
    ("writeinfojson", Switch("--write-info-json", Some("--no-write-info-json"))),
    ("writelink", Switch("--write-link", None)),
    ("writesubtitles", Switch("--write-subs", Some("--no-write-subs"))),
    ("writethumbnail", Switch("--write-thumbnail", Some("--no-write-thumbnail"))),
    ("writeurllink", Switch("--write-url-link", None)),
    ("writewebloclink", Switch("--write-webloc-link", None)),
];

pub fn flags(key: &str, value: &PyValue) -> Result<Vec<String>, String> {
    let refused = || key.to_owned();
    let (_, shape) = TABLE.iter().find(|(k, _)| *k == key).ok_or_else(refused)?;
    if *value == PyValue::None {
        return Ok(Vec::new());
    }
    let pair = |flag: &str, value: String| format!("{flag}={value}");
    Ok(match shape {
        Switch(on, off) => if truthy(value) { Some(*on) } else { *off }.map(String::from).into_iter().collect(),
        Fixed(on, off) => if truthy(value) { *on } else { *off }.iter().map(|s| (*s).to_owned()).collect(),
        Value(flag, sep) => vec![pair(flag, text(value, *sep).ok_or_else(refused)?)],
        Headers => dict(value)
            .ok_or_else(refused)?
            .iter()
            .map(|(name, v)| Some(pair("--add-headers", format!("{}:{}", name.as_str()?, scalar(v)?))))
            .collect::<Option<_>>()
            .ok_or_else(refused)?,
        ExtractorArgs => extractor_args(value).ok_or_else(refused)?,
        Ranges => match value {
            PyValue::List(ranges) => ranges
                .iter()
                .map(|r| {
                    Some(pair("--download-sections", format!("*{}-{}", time(r, "start_time")?, time(r, "end_time")?)))
                })
                .collect::<Option<_>>()
                .ok_or_else(refused)?,
            _ => return Err(refused()),
        },
        Postprocessors => {
            let each = match value {
                PyValue::List(list) => list.as_slice(),
                PyValue::Dict(_) => std::slice::from_ref(value),
                _ => return Err(refused()),
            };
            let mut out = Vec::new();
            for pp in each {
                out.extend(postprocessor(pp)?);
            }
            out
        }
        Provider => Vec::new(),
    })
}

pub fn postprocessor(pp: &PyValue) -> Result<Vec<String>, String> {
    let key = pp.get("key").and_then(PyValue::as_str).unwrap_or_default();
    let refused = || key.to_owned();
    let arg = |name: &str| pp.get(name).filter(|v| **v != PyValue::None);
    let given = |name: &str, flag: &str| -> Result<Option<String>, String> {
        arg(name).map(|v| text(v, Some(",")).map(|t| format!("{flag}={t}")).ok_or_else(refused)).transpose()
    };
    let on = |name: &str| arg(name).is_none_or(truthy);
    let out: Vec<Option<String>> = match key {
        "FFmpegExtractAudio" => vec![
            Some("--extract-audio".into()),
            given("preferredcodec", "--audio-format")?,
            given("preferredquality", "--audio-quality")?,
        ],
        "FFmpegMetadata" => vec![
            on("add_metadata").then(|| "--embed-metadata".into()),
            on("add_chapters").then(|| "--embed-chapters".into()),
            (arg("add_infojson") == Some(&PyValue::Bool(true))).then(|| "--embed-info-json".into()),
        ],
        "EmbedThumbnail" => vec![Some("--embed-thumbnail".into())],
        "FFmpegEmbedSubtitle" => vec![Some("--embed-subs".into())],
        "FFmpegSplitChapters" => vec![Some("--split-chapters".into())],
        "FFmpegConcat" => vec![Some("--concat-playlist=always".into())],
        "FFmpegThumbnailsConvertor" => {
            vec![Some(given("format", "--convert-thumbnails")?.unwrap_or_else(|| "--convert-thumbnails=jpg".into()))]
        }
        "FFmpegSubtitlesConvertor" => vec![given("format", "--convert-subs")?],
        "FFmpegVideoConvertor" => vec![given("preferedformat", "--recode-video")?],
        "FFmpegVideoRemuxer" => vec![given("preferedformat", "--remux-video")?],
        "SponsorBlock" => {
            vec![Some(given("categories", "--sponsorblock-mark")?.unwrap_or_else(|| "--sponsorblock-mark=all".into()))]
        }
        "ModifyChapters" => {
            let patterns = match arg("remove_chapters_patterns") {
                Some(PyValue::List(list)) => list
                    .iter()
                    .map(|p| p.as_str().map(|p| format!("--remove-chapters={p}")))
                    .collect::<Option<Vec<_>>>()
                    .ok_or_else(refused)?,
                Some(_) => return Err(refused()),
                None => Vec::new(),
            };
            let mut out = vec![given("remove_sponsor_segments", "--sponsorblock-remove")?];
            out.extend(patterns.into_iter().map(Some));
            out
        }
        _ => return Err(refused()),
    };
    let out: Vec<String> = out.into_iter().flatten().collect();
    if out.is_empty() { Err(refused()) } else { Ok(out) }
}

fn truthy(value: &PyValue) -> bool {
    match value {
        PyValue::None => false,
        PyValue::Bool(b) => *b,
        PyValue::Int(i) => *i != 0,
        PyValue::Float(f) => *f != 0.0,
        PyValue::Str(s) => !s.is_empty(),
        PyValue::List(items) => !items.is_empty(),
        PyValue::Dict(pairs) => !pairs.is_empty(),
    }
}

fn scalar(value: &PyValue) -> Option<String> {
    match value {
        PyValue::Str(s) => Some(s.clone()),
        PyValue::Int(i) => Some(i.to_string()),
        PyValue::Float(f) => Some(f.to_string()),
        _ => None,
    }
}

fn text(value: &PyValue, sep: Option<&str>) -> Option<String> {
    match (value, sep) {
        (PyValue::List(items), Some(sep)) => Some(items.iter().map(scalar).collect::<Option<Vec<_>>>()?.join(sep)),
        _ => scalar(value),
    }
}

fn dict(value: &PyValue) -> Option<&[(PyValue, PyValue)]> {
    match value {
        PyValue::Dict(pairs) => Some(pairs),
        _ => None,
    }
}

fn time(range: &PyValue, key: &str) -> Option<String> {
    range.get(key).and_then(scalar)
}

fn extractor_args(value: &PyValue) -> Option<Vec<String>> {
    dict(value)?
        .iter()
        .map(|(ie, args)| {
            let args = dict(args)?
                .iter()
                .map(|(name, v)| Some(format!("{}={}", name.as_str()?, text(v, Some(","))?)))
                .collect::<Option<Vec<_>>>()?;
            Some(format!("--extractor-args={}:{}", ie.as_str()?, args.join(";")))
        })
        .collect()
}
