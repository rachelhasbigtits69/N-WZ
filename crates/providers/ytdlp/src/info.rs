//! What yt-dlp reports before downloading. `probe_args`, `probe`: the `-J` probe for the quality menu; `is_playlist`:
//! its kind; `meta_args`, `Meta`: names, sizes and item count for the chosen format, without downloading.

use serde_json::Value;

use crate::naming::{ITEM, PLAYLIST};

const NAME: &str = "[rmlx-name] ";
const SIZE: &str = "[rmlx-size] ";
const COUNT: &str = "[rmlx-count] ";

pub(crate) fn probe_args(format: Option<&str>) -> Vec<String> {
    let mut args = vec!["--dump-single-json".to_owned(), "--playlist-items=0".to_owned()];
    args.extend(format.filter(|f| !f.starts_with("ba/b-")).map(|f| format!("--format={f}")));
    args
}

pub(crate) fn probe(stdout: &str) -> Option<Value> {
    serde_json::from_str::<Value>(stdout.trim()).ok().filter(Value::is_object)
}

pub(crate) fn is_playlist(probe: &Value) -> bool {
    probe.get("entries").is_some()
}

pub(crate) fn meta_args(format: &str, playlist: bool) -> Vec<String> {
    vec![
        "--simulate".to_owned(),
        format!("--format={format}"),
        format!("--output={}", if playlist { PLAYLIST } else { ITEM }),
        format!("--print=video:{NAME}%(filename)s"),
        format!("--print=video:{SIZE}%(filesize_approx,filesize|0)s"),
        format!("--print=playlist:{COUNT}%(playlist_count|0)s"),
    ]
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Meta {
    pub names: Vec<String>,
    pub size: u64,
    pub count: u64,
}

impl Meta {
    pub fn line(&mut self, line: &str) {
        let number = |text: &str| text.trim().parse::<f64>().map_or(0, |n| n.max(0.0) as u64);
        if let Some(name) = line.strip_prefix(NAME) {
            self.names.push(name.to_owned());
        } else if let Some(size) = line.strip_prefix(SIZE) {
            self.size += number(size);
        } else if let Some(count) = line.strip_prefix(COUNT) {
            self.count = number(count);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Meta, is_playlist, probe};

    #[test]
    fn a_playlists_items_add_up() {
        let mut meta = Meta::default();
        for line in [
            "[youtube] x: Downloading webpage",
            "[rmlx-name] Channel.mp4",
            "[rmlx-size] 100",
            "[rmlx-name] Channel.webm",
            "[rmlx-size] 50.0",
            "[rmlx-count] 2",
        ] {
            meta.line(line);
        }
        assert_eq!(meta, Meta { names: vec!["Channel.mp4".into(), "Channel.webm".into()], size: 150, count: 2 });
        assert!(is_playlist(&probe(r#"{"_type": "playlist", "entries": []}"#).unwrap()));
        assert!(!is_playlist(&probe(r#"{"formats": []}"#).unwrap()));
    }
}
