//! Shared helpers for the join, extract and compress steps; a failed file is kept and the task goes on, unless
//! cancelled or refused for safety. `root`: the task's named item; `rescan`: refreshes files after a step; `listing`:
//! regular files, links skipped.

mod compress;
mod extract;
mod join;

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use rmlx_tools::files;
use rmlx_types::{FileEntry, FileSet, StepId};

pub(crate) use compress::Compress;
pub(crate) use extract::Extract;
pub(crate) use join::Join;

fn root(files: &FileSet) -> Option<PathBuf> {
    Some(files.base.join(files.name()?))
}

fn rescan(folder: &Path, mut files: FileSet, old: &Path, new: &[PathBuf], step: StepId) -> FileSet {
    let (gone, kept): (Vec<FileEntry>, Vec<FileEntry>) =
        files.files.into_iter().partition(|f| f.path.starts_with(old) || new.iter().any(|n| f.path.starts_with(n)));
    let gone: HashMap<PathBuf, FileEntry> = gone.into_iter().map(|f| (f.path.clone(), f)).collect();
    let mut fresh = Vec::new();
    for new in new {
        let full = folder.join(new);
        let found = if full.is_dir() { files::walk(&full).unwrap_or_default() } else { vec![full] };
        for path in found {
            let Ok(meta) = fs::symlink_metadata(&path) else { continue };
            if !meta.is_file() {
                continue;
            }
            let rel = path.strip_prefix(folder).unwrap_or(&path).to_path_buf();
            match gone.get(&rel) {
                Some(entry) if entry.size == meta.len() => fresh.push(entry.clone()),
                _ => fresh.push(crate::entry(rel, meta.len(), step)),
            }
        }
    }
    fresh.extend(kept);
    files.files = fresh;
    files
}

fn listing(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| fs::symlink_metadata(e.path()).is_ok_and(|m| m.is_file()))
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

fn file_name(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

#[cfg(test)]
mod tests;
