//! Checking yt-dlp options by their Python API names. `check`: holds a `User` to safe keys that cannot run programs,
//! read files or write outside the task folder; `of`: turns one option into flags.

use std::path::{Component, Path};

pub mod flags;

const ALLOWED: &[&str] = &[
    "age_limit",
    "allow_multiple_audio_streams",
    "allow_multiple_video_streams",
    "check_formats",
    "concurrent_fragment_downloads",
    "continuedl",
    "dateafter",
    "datebefore",
    "extract_flat",
    "extractor_args",
    "format",
    "format_sort",
    "fragment_retries",
    "geo_bypass",
    "geo_bypass_country",
    "http_chunk_size",
    "http_headers",
    "ignoreerrors",
    "keepvideo",
    "lazy_playlist",
    "live_from_start",
    "matchtitle",
    "max_filesize",
    "max_sleep_interval",
    "merge_output_format",
    "min_filesize",
    "noplaylist",
    "nopart",
    "outtmpl",
    "overwrites",
    "password",
    "playlist_items",
    "playlistend",
    "playlistrandom",
    "playlistreverse",
    "playliststart",
    "postprocessors",
    "prefer_free_formats",
    "ratelimit",
    "rejecttitle",
    "restrictfilenames",
    "retries",
    "skip_unavailable_fragments",
    "sleep_interval",
    "sleep_interval_requests",
    "socket_timeout",
    "subtitlesformat",
    "subtitleslangs",
    "throttledratelimit",
    "trim_file_name",
    "twofactor",
    "updatetime",
    "username",
    "videopassword",
    "wait_for_video",
    "windowsfilenames",
    "writeautomaticsub",
    "writedescription",
    "writeinfojson",
    "writesubtitles",
    "writethumbnail",
];

pub fn check(key: &str, text: Option<&str>) -> Result<(), String> {
    let escapes = |t: &str| {
        let path = Path::new(t);
        path.has_root() || t.contains(':') || path.components().any(|part| part == Component::ParentDir)
    };
    let refused = !ALLOWED.contains(&key) || (key == "outtmpl" && text.is_none_or(escapes));
    if refused { Err(key.to_owned()) } else { Ok(()) }
}

#[cfg(test)]
mod tests {
    use super::flags::flags;
    use super::{ALLOWED, check};
    use crate::task::py_literal::{PyValue, parse};

    fn of(key: &str, value: &str) -> Result<Vec<String>, String> {
        flags(key, &parse(value).map_err(|e| e.to_string())?)
    }

    #[test]
    fn every_user_key_has_a_flag() {
        assert_eq!(ALLOWED.iter().find(|k| flags(k, &PyValue::None).is_err()), None);
    }

    #[test]
    fn keys_become_flags_and_one_without_a_flag_is_refused_by_name() {
        assert_eq!(of("writesubtitles", "True"), Ok(vec!["--write-subs".into()]));
        assert_eq!(of("overwrites", "False"), Ok(vec!["--no-overwrites".into()]));
        assert_eq!(of("playlist_items", "'1:3'"), Ok(vec!["--playlist-items=1:3".into()]));
        assert_eq!(of("subtitleslangs", "['en', 'bn']"), Ok(vec!["--sub-langs=en,bn".into()]));
        assert_eq!(
            of("http_headers", "{'Referer': 'https://a.test'}"),
            Ok(vec!["--add-headers=Referer:https://a.test".into()])
        );
        assert_eq!(of("format", "'bv*+ba'"), Ok(vec![]), "the provider sets the format itself");
        assert_eq!(of("retries", "None"), Ok(vec![]));
        let pp = "[{'key': 'FFmpegExtractAudio', 'preferredcodec': 'mp3', 'preferredquality': '320'}]";
        assert_eq!(
            of("postprocessors", pp),
            Ok(["--extract-audio", "--audio-format=mp3", "--audio-quality=320"].map(String::from).to_vec())
        );
        assert_eq!(of("postprocessors", "{'key': 'Exec', 'exec_cmd': 'id'}"), Err("Exec".into()));
        assert_eq!(of("exec", "'id'"), Err("exec".into()));
        assert_eq!(of("cookiefile", "'/etc/passwd'"), Err("cookiefile".into()));
        assert_eq!(of("retries", "True"), Err("retries".into()));
        assert_eq!(check("proxy", None), Err("proxy".into()), "a key only the owner and sudo users may set");
        assert!(flags("proxy", &PyValue::Str("socks5://h".into())).is_ok());
    }
}
