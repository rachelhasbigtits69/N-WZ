//! Working files passed between pipeline steps. `FileEntry`, `Part` (a byte range, never written), `SourceDetails`;
//! `FileSet`: `total_size`, `name`, `title` (the archive's own name once packed, also inside its folder),
//! `is_single_file`; `whole_name`: strips volume suffixes; `natural`: natural sort order.

use std::cmp::Ordering;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::task::lifecycle::StepId;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum FileKind {
    Video,
    Audio,
    Image,
    Archive,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Part {
    pub source: PathBuf,
    pub offset: u64,
    pub len: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileEntry {
    pub path: PathBuf,
    pub size: u64,
    pub kind: FileKind,
    pub origin_step: Option<StepId>,
    #[serde(default)]
    pub part: Option<Part>,
}

impl FileEntry {
    #[must_use]
    pub fn new(path: impl Into<PathBuf>, size: u64, kind: FileKind) -> Self {
        Self { path: path.into(), size, kind, origin_step: None, part: None }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceDetails {
    pub filename: Option<String>,
    pub caption: Option<String>,
    pub mime: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileSet {
    pub files: Vec<FileEntry>,
    #[serde(default)]
    pub base: PathBuf,
    #[serde(default)]
    pub source: Option<SourceDetails>,
}

impl From<Vec<FileEntry>> for FileSet {
    fn from(files: Vec<FileEntry>) -> Self {
        Self { files, ..Self::default() }
    }
}

impl FileSet {
    #[must_use]
    pub fn total_size(&self) -> u64 {
        self.files.iter().map(|f| f.size).sum()
    }

    #[must_use]
    pub fn name(&self) -> Option<String> {
        let top = |path: &Path| {
            let under = path.strip_prefix(&self.base).unwrap_or(path);
            under.components().find_map(|c| match c {
                Component::Normal(name) => Some(name.to_string_lossy().into_owned()),
                _ => None,
            })
        };
        let first = top(&self.files.first()?.path)?;
        let top_level = |path: &Path| path.strip_prefix(&self.base).unwrap_or(path).parent() == Some(Path::new(""));
        let whole = |entry: &FileEntry| match (&entry.part, entry.origin_step) {
            (Some(part), _) => top(&part.source),
            (None, Some(StepId::Split | StepId::Compress)) if top_level(&entry.path) => whole_name(&top(&entry.path)?),
            _ => None,
        };
        let wholes: Option<Vec<String>> = self.files.iter().map(whole).collect();
        match wholes {
            Some(wholes) if wholes.iter().all(|w| *w == wholes[0]) => wholes.into_iter().next(),
            _ => Some(first),
        }
    }

    #[must_use]
    pub fn title(&self) -> Option<String> {
        let packed = |entry: &FileEntry| {
            let name =
                entry.path.file_name().filter(|_| entry.origin_step == Some(StepId::Compress))?.to_string_lossy();
            Some(whole_name(&name).unwrap_or_else(|| name.into_owned()))
        };
        let first = self.files.first().and_then(packed);
        if first.is_some() && self.files.iter().all(|f| packed(f) == first) { first } else { self.name() }
    }

    #[must_use]
    pub fn is_single_file(&self) -> bool {
        match &self.files[..] {
            [only] => only.path.strip_prefix(&self.base).unwrap_or(&only.path).parent() == Some(Path::new("")),
            _ => false,
        }
    }
}

fn whole_name(name: &str) -> Option<String> {
    let digits = |s: &str| s.len() == 3 && s.bytes().all(|b| b.is_ascii_digit());
    if let Some((stem, n)) = name.rsplit_once('.')
        && digits(n)
        && !stem.is_empty()
    {
        return Some(stem.to_owned());
    }
    let (stem, ext) = name.rsplit_once('.')?;
    let (base, n) = stem.rsplit_once(".part")?;
    digits(n).then(|| format!("{base}.{ext}"))
}

#[must_use]
pub fn natural(a: &str, b: &str) -> Ordering {
    fn chunk(s: &str) -> (bool, &str, &str) {
        let digits = s.starts_with(|c: char| c.is_ascii_digit());
        let end = s.find(|c: char| c.is_ascii_digit() != digits).unwrap_or(s.len());
        (digits, &s[..end], &s[end..])
    }
    let (mut a, mut b) = (a, b);
    while !a.is_empty() && !b.is_empty() {
        let ((a_digits, a_chunk, a_rest), (b_digits, b_chunk, b_rest)) = (chunk(a), chunk(b));
        let order = match (a_digits, b_digits) {
            (true, true) => {
                let (x, y) = (a_chunk.trim_start_matches('0'), b_chunk.trim_start_matches('0'));
                x.len().cmp(&y.len()).then_with(|| x.cmp(y))
            }
            (true, false) => Ordering::Less,
            (false, true) => Ordering::Greater,
            (false, false) => a_chunk.cmp(b_chunk),
        };
        if order != Ordering::Equal {
            return order;
        }
        (a, b) = (a_rest, b_rest);
    }
    a.len().cmp(&b.len())
}

#[cfg(test)]
mod tests {
    use super::{FileEntry, FileKind, FileSet, Part, StepId};

    fn set(paths: &[&str]) -> FileSet {
        paths.iter().map(|p| FileEntry::new(*p, 1, FileKind::Other)).collect::<Vec<_>>().into()
    }

    #[test]
    fn total_size_adds_every_file() {
        let entry = |size| FileEntry::new("a", size, FileKind::Other);
        assert_eq!(FileSet::from(vec![entry(3), entry(4)]).total_size(), 7);
    }

    #[test]
    fn the_name_is_the_first_component_under_base() {
        assert_eq!(set(&["a/x", "a/y"]).name().as_deref(), Some("a"));
        let copied = FileSet { base: "c".into(), ..set(&["c/b/x"]) };
        assert_eq!(copied.name().as_deref(), Some("b"));
        assert!(set(&["a.mkv"]).is_single_file() && !set(&["a/x"]).is_single_file());
        assert_eq!(set(&[]).name(), None);
    }

    #[test]
    fn parts_and_volumes_of_one_file_keep_its_name() {
        let made = |step, paths: &[&str]| {
            let mut files = set(paths);
            files.files.iter_mut().for_each(|f| f.origin_step = Some(step));
            files.name()
        };
        assert_eq!(made(StepId::Split, &["a.part001.mkv", "a.part002.mkv"]).as_deref(), Some("a.mkv"));
        assert_eq!(made(StepId::Compress, &["x.zip.001"]).as_deref(), Some("x.zip"), "one volume");
        assert_eq!(set(&["x.zip.001", "x.zip.002"]).name().as_deref(), Some("x.zip.001"), "downloaded as parts");
        let part = |n: u64| {
            let mut entry = FileEntry::new(format!("a.mkv.00{n}"), 5, FileKind::Video);
            entry.part = Some(Part { source: "a.mkv".into(), offset: 5 * n, len: 5 });
            entry
        };
        assert_eq!(FileSet::from(vec![part(1), part(2)]).name().as_deref(), Some("a.mkv"));
        assert_eq!(made(StepId::Split, &["a.part001.mkv", "b.part002.mkv"]).as_deref(), Some("a.part001.mkv"));
    }

    #[test]
    fn a_packed_file_shows_the_archives_name_even_inside_its_folder() {
        let titled = |paths: &[&str]| {
            let mut files = set(paths);
            files.files.iter_mut().for_each(|f| f.origin_step = Some(StepId::Compress));
            files.title()
        };
        assert_eq!(titled(&["new/new.dat.zip"]).as_deref(), Some("new.dat.zip"));
        assert_eq!(titled(&["new/new.dat.zip.001", "new/new.dat.zip.002"]).as_deref(), Some("new.dat.zip"));
        assert_eq!(titled(&["a/x.zip", "a/y.zip"]).as_deref(), Some("a"));
        assert_eq!(set(&["a/x.zip"]).title().as_deref(), Some("a"), "downloaded, not packed here");
    }

    #[test]
    fn a_part_survives_serde() {
        let mut entry = FileEntry::new("a.mkv.001", 5, FileKind::Video);
        entry.part = Some(Part { source: "a.mkv".into(), offset: 10, len: 5 });
        let json = serde_json::to_string(&entry).unwrap();
        assert_eq!(serde_json::from_str::<FileEntry>(&json).unwrap(), entry);
        let old = r#"{"path":"a","size":1,"kind":"Other","origin_step":null}"#;
        assert_eq!(serde_json::from_str::<FileEntry>(old).unwrap(), FileEntry::new("a", 1, FileKind::Other));
    }
}
