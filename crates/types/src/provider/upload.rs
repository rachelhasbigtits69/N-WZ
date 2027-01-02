//! Uploader inputs and outputs. `UploadJob`: files, name, `keep_files` when seeding; `Uploaded`, `SentFile`, `Link`,
//! `CloneStats`: results for the completion message; `Sent`: what a task has uploaded so far, and the files still
//! to come; `NO_FILES`, `CORRUPTED`: the failures of a leech that had no file, or none Telegram takes; `MsgRef`: a
//! Telegram message.

use serde::{Deserialize, Serialize};

use crate::ids::{ChatRef, UserId};
use crate::provider::download::Left;
use crate::schema::Role;
use crate::task::files::FileSet;
use crate::task::options::TaskOptions;
use crate::task::spec::{Destination, Origin, TaskSpec};

pub const NO_FILES: &str = "ul_tg.no_files";
pub const CORRUPTED: &str = "ul_tg.corrupted";

#[derive(Debug, Clone, PartialEq)]
pub struct UploadJob {
    pub files: FileSet,
    pub dest: Destination,
    pub opts: TaskOptions,
    pub origin: Origin,
    pub owner: UserId,
    pub role: Role,
    pub name: String,
    pub keep_files: bool,
}

impl UploadJob {
    #[must_use]
    pub fn new(spec: &TaskSpec, role: Role, files: FileSet, name: String, keep_files: bool) -> Self {
        Self {
            files,
            dest: spec.dest.clone(),
            opts: spec.opts.clone(),
            origin: spec.origin.clone(),
            owner: spec.owner,
            role,
            name,
            keep_files,
        }
    }

    #[must_use]
    pub fn owner(files: FileSet, dest: Destination) -> Self {
        Self {
            name: files.name().unwrap_or_default(),
            files,
            dest,
            opts: TaskOptions::default(),
            origin: Origin::Api { token: 0 },
            owner: UserId(0),
            role: Role::Owner,
            keep_files: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SentFile {
    pub name: String,
    pub chat: Option<ChatRef>,
    pub message: i64,
    pub link: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum LinkKind {
    Cloud,
    Mega,
    Index,
    View,
    Telegram,
    Rclone,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Link {
    pub name: String,
    pub url: String,
    pub kind: LinkKind,
    pub size: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Content {
    Folder,
    Mime(String),
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CloneStats {
    pub copied: u32,
    pub asked: u32,
    pub destinations: u32,
    pub filtered: u32,
    pub failed: u32,
    pub skipped_chats: u32,
    pub restricted: Vec<i64>,
    pub base: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Uploaded {
    pub files: Vec<SentFile>,
    pub links: Vec<Link>,
    pub content: Option<Content>,
    pub file_count: u32,
    pub folder_count: u32,
    pub corrupted: u32,
    pub path: Option<String>,
    #[serde(default)]
    pub failed: Vec<(String, String)>,
    #[serde(default)]
    pub clone: Option<CloneStats>,
}

impl Uploaded {
    pub fn extend(&mut self, next: Self) {
        self.files.extend(next.files);
        self.links.extend(next.links);
        self.file_count += next.file_count;
        self.folder_count += next.folder_count;
        self.corrupted += next.corrupted;
        self.failed.extend(next.failed);
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sent {
    pub name: String,
    pub size: u64,
    pub uploaded: Uploaded,
    pub left: Left,
}

impl Sent {
    #[must_use]
    pub fn new(name: String, size: u64, uploaded: Uploaded) -> Self {
        Self { name, size, uploaded, left: Left::default() }
    }

    pub fn add(&mut self, size: u64, uploaded: Uploaded) {
        self.size = self.size.saturating_add(size);
        self.uploaded.extend(uploaded);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct MsgRef {
    pub chat: i64,
    pub message: i64,
}

#[cfg(test)]
mod tests {
    use super::{CloneStats, Content, Link, LinkKind, SentFile, Uploaded};
    use crate::ids::ChatRef;

    #[test]
    fn uploaded_survives_serde() {
        let uploaded = Uploaded {
            files: vec![SentFile {
                name: "a.mkv".into(),
                chat: Some(ChatRef { chat: -100, thread: Some(7) }),
                message: 5,
                link: None,
            }],
            links: vec![Link { name: "a".into(), url: "https://x".into(), kind: LinkKind::Index, size: Some(9) }],
            content: Some(Content::Mime("video/x-matroska".into())),
            file_count: 1,
            folder_count: 0,
            corrupted: 1,
            path: Some("remote:a".into()),
            failed: vec![("Pixeldrain".into(), "quota".into())],
            clone: Some(CloneStats { copied: 2, restricted: vec![4, 5], ..CloneStats::default() }),
        };
        let json = serde_json::to_string(&uploaded).unwrap();
        assert_eq!(serde_json::from_str::<Uploaded>(&json).unwrap(), uploaded);
    }
}
