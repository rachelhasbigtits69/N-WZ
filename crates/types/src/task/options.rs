//! Every WZML-X mirror and leech flag as a typed field. `TaskOptions`: all flags; `Seed`, `Ffmpeg`, `Merge`,
//! `Archive`, `Force`, `OptionValue` and others: their values. Header values are secrets. `thumbnail_layout`: reads
//! `AxB`, at most `MAX_SHOTS` pictures, which also caps `-ss`.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::secret::Secret;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum OptionValue {
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    List(Vec<OptionValue>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum UploadAs {
    Document,
    Media,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Transmission {
    Hybrid,
    Bot,
    User,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Force {
    pub run: bool,
    pub download: bool,
    pub upload: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Seed {
    pub ratio: Option<f64>,
    pub minutes: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Ffmpeg {
    Presets(Vec<String>),
    Commands(Vec<String>),
    Resolved(Vec<Vec<String>>),
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BulkRange {
    pub start: Option<u32>,
    pub end: Option<u32>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Archive {
    pub password: Option<Secret>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SampleVideo {
    pub seconds: Option<u32>,
    pub part_seconds: Option<u32>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Screenshots {
    pub count: Option<u32>,
}

pub const MAX_SHOTS: u32 = 50;

#[must_use]
pub fn thumbnail_layout(raw: &str) -> Option<(u32, u32)> {
    let other = |c: char| !c.is_ascii_digit();
    let (cols, rest) = raw.split_at(raw.find(other)?);
    let (cols, rows): (u32, u32) = (cols.parse().ok()?, rest.trim_start_matches(other).parse().ok()?);
    (1..=MAX_SHOTS).contains(&cols.checked_mul(rows)?).then_some((cols, rows))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Merge {
    pub group: String,
    pub total: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BasicAuth {
    pub user: Option<String>,
    pub password: Option<Secret>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TaskOptions {
    pub upload_as: Option<UploadAs>,
    pub select: bool,
    pub join: bool,
    #[serde(default)]
    pub stream: Option<u32>,
    pub sample_video: Option<SampleVideo>,
    pub screenshots: Option<Screenshots>,
    pub force: Force,
    pub transmission: Option<Transmission>,
    pub debrid: bool,
    #[serde(default)]
    pub real_debrid: bool,
    pub seed: Option<Seed>,
    pub bulk: Option<BulkRange>,
    pub extract: Option<Archive>,
    pub compress: Option<Archive>,
    pub multi: u32,
    pub split_size: Option<u64>,
    pub name: Option<String>,
    pub folder: Option<String>,
    #[serde(default)]
    pub merge: Option<Merge>,
    pub metadata: Option<String>,
    pub category: Option<String>,
    pub rclone_flags: Option<String>,
    #[serde(default)]
    pub sync: bool,
    #[serde(default)]
    pub ytdlp_options: Option<String>,
    pub auth: Option<BasicAuth>,
    pub headers: Vec<(String, Secret)>,
    pub thumbnail: Option<String>,
    pub convert_audio: Option<String>,
    pub convert_video: Option<String>,
    pub name_swap: Option<String>,
    pub thumbnail_layout: Option<String>,
    pub ffmpeg: Option<Ffmpeg>,
    pub provider: BTreeMap<String, BTreeMap<String, OptionValue>>,
}
