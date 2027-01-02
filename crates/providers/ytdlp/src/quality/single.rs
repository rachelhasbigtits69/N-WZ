//! One video's quality menu. `Formats::new`: groups formats and bit rates from the probe, order deciding whether mp4
//! takes m4a audio, and keeps the best of each height, H.264 in mp4 first as every phone plays it; `main`: one button
//! per height, its size with the sound; `every`: all the formats; `rates`: bit rate buttons; `label`: a name with its
//! size; `shown`, `truthy`: JSON fields.

use std::collections::BTreeMap;

use rmlx_types::readable;
use serde_json::Value;

use super::{Act, Menu};

type Rate = (String, u64, String);

#[derive(Debug, Default, PartialEq)]
pub(crate) struct Formats {
    groups: Vec<(String, Vec<Rate>)>,
    heights: BTreeMap<u64, Best>,
    sound: [u64; 2],
}

#[derive(Debug, PartialEq)]
struct Best {
    rank: (bool, bool, bool),
    size: u64,
    m4a: bool,
    format: String,
}

fn label(name: &str, size: u64) -> String {
    if size == 0 { name.to_owned() } else { format!("{name}  ·  {}", readable::size(size)) }
}

fn shown(item: &Value, key: &str) -> Option<String> {
    match item.get(key)? {
        Value::Null => None,
        Value::String(s) => Some(s.clone()),
        other => Some(other.to_string()),
    }
}

fn truthy(item: &Value, key: &str) -> bool {
    match item.get(key) {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64() != Some(0.0),
        Some(Value::String(s)) => !s.is_empty(),
        Some(_) => true,
    }
}

impl Formats {
    pub fn new(probe: &Value) -> Self {
        let mut formats = Self::default();
        let mut m4a = false;
        for item in probe.get("formats").and_then(Value::as_array).into_iter().flatten() {
            let Some(tbr) = shown(item, "tbr").filter(|_| truthy(item, "tbr")) else { continue };
            let text = |key: &str| shown(item, key).unwrap_or_else(|| "None".into());
            let id = text("format_id");
            let size = ["filesize", "filesize_approx"]
                .iter()
                .find(|k| truthy(item, k))
                .and_then(|k| item.get(*k)?.as_f64())
                .map_or(0, |n| n as u64);
            let (name, format) = if text("video_ext") == "none"
                && (text("resolution") == "audio only" || text("acodec") != "none")
            {
                let is_m4a = text("audio_ext") == "m4a";
                m4a |= is_m4a;
                formats.sound[0] = size;
                if is_m4a {
                    formats.sound[1] = size;
                }
                let codec = shown(item, "acodec").filter(|_| truthy(item, "acodec")).unwrap_or_else(|| id.clone());
                (format!("{codec}-{}", text("ext")), id)
            } else if truthy(item, "height") {
                let (height, ext) = (text("height"), text("ext"));
                let fps = if truthy(item, "fps") { text("fps") } else { String::new() };
                let audio = if m4a && ext == "mp4" { "[ext=m4a]" } else { "" };
                let format = format!("{id}+ba{audio}/b[height=?{height}]");
                let rank = (ext == "mp4", text("vcodec").starts_with("avc"), size > 0);
                if let Ok(height) = height.parse()
                    && formats.heights.get(&height).is_none_or(|best| best.rank <= rank)
                {
                    formats.heights.insert(height, Best { rank, size, m4a: !audio.is_empty(), format: format.clone() });
                }
                (format!("{height}p{fps}-{ext}"), format)
            } else {
                continue;
            };
            let at = formats.groups.iter().position(|(n, _)| *n == name).unwrap_or_else(|| {
                formats.groups.push((name, Vec::new()));
                formats.groups.len() - 1
            });
            let rates = &mut formats.groups[at].1;
            match rates.iter_mut().find(|(t, ..)| *t == tbr) {
                Some(slot) => *slot = (tbr, size, format),
                None => rates.push((tbr, size, format)),
            }
        }
        formats
    }

    pub fn main(&self) -> Menu {
        let best = Menu::new("dl_ytdlp.quality.video", 2).add("Best quality", Act::Pick("bv*+ba/b".into()));
        let menu = self
            .heights
            .iter()
            .rev()
            .fold(best, |menu, (height, best)| {
                let size = if best.size == 0 { 0 } else { best.size + self.sound[usize::from(best.m4a)] };
                menu.add(label(&format!("{height}p"), size), Act::Pick(best.format.clone()))
            })
            .add("MP3", Act::Mp3)
            .add("Best audio", Act::Pick("ba/b".into()))
            .add("Other audio", Act::Formats);
        let menu = if self.groups.is_empty() { menu } else { menu.footer("All formats", Act::Every) };
        menu.footer("Cancel", Act::Cancel)
    }

    pub fn every(&self) -> Menu {
        self.groups
            .iter()
            .enumerate()
            .fold(Menu::new("dl_ytdlp.quality.every", 2), |menu, (i, (name, rates))| match rates.as_slice() {
                [(_, size, format)] => menu.add(label(name, *size), Act::Pick(format.clone())),
                _ => menu.add(name.clone(), Act::Rates(i)),
            })
            .footer("← Back", Act::Main)
            .footer("Cancel", Act::Cancel)
    }

    pub fn rates(&self, group: usize) -> Menu {
        let Some((name, rates)) = self.groups.get(group) else { return Menu::new("dl_ytdlp.quality.bitrate", 2) };
        let menu = Menu { args: vec![("name".into(), name.clone())], ..Menu::new("dl_ytdlp.quality.bitrate", 2) };
        rates
            .iter()
            .fold(menu, |menu, (tbr, size, format)| {
                menu.add(label(&format!("{tbr}K"), *size), Act::Pick(format.clone()))
            })
            .footer("← Back", Act::Every)
            .footer("Cancel", Act::Cancel)
    }
}
