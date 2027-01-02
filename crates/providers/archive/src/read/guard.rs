//! Decides where each entry may land: never outside the folder, never through a link, never past the byte limit.
//! `safe`: sanitizes a path, refusing absolute or `..`; `Guard`: writes and counts entries, `abort` removes them;
//! `aside`: renames existing files as 7z's `-aot`.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};

use rmlx_tools::files;
use rmlx_types::{FileEntry, StepId, TaskError};

use crate::meter::Meter;
use crate::{failed, over_limit, unsafe_entry};
use rmlx_tools::files::is_link;

const PAX: &str = "@PaxHeader";

pub(crate) fn safe(raw: &str) -> Result<Option<PathBuf>, TaskError> {
    let drive = raw.as_bytes().get(1) == Some(&b':') && raw.as_bytes()[0].is_ascii_alphabetic();
    if raw.starts_with(['/', '\\']) || drive {
        return Err(unsafe_entry(format!("absolute path {raw}")));
    }
    let mut path = PathBuf::new();
    for part in raw.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => return Err(unsafe_entry(format!("{raw} leaves its folder"))),
            PAX => return Ok(None),
            _ => path.push(files::name(part)),
        }
    }
    Ok((!path.as_os_str().is_empty()).then_some(path))
}

#[derive(Debug)]
pub(crate) struct Guard<'m> {
    meter: &'m Meter,
    into: PathBuf,
    limit: Option<u64>,
    written: u64,
    made: Vec<(PathBuf, u64)>,
}

impl<'m> Guard<'m> {
    pub(crate) fn new(meter: &'m Meter, into: PathBuf, limit: Option<u64>) -> Self {
        Self { meter, into, limit, written: 0, made: Vec::new() }
    }

    pub(crate) fn check(&self, raw: &str) -> Result<(), TaskError> {
        safe(raw).map(drop)
    }

    pub(crate) fn dir(&mut self, raw: &str) -> Result<(), TaskError> {
        match safe(raw)? {
            Some(rel) => self.dirs(&self.into.join(rel)),
            None => self.dirs(&self.into.clone()),
        }
    }

    pub(crate) fn file(&mut self, raw: &str, data: &mut dyn Read) -> Result<(), TaskError> {
        let Some(rel) = safe(raw)? else { return Ok(()) };
        let rel = self.into.join(rel);
        self.dirs(rel.parent().unwrap_or(Path::new("")))?;
        let full = self.meter.folder().join(&rel);
        if fs::symlink_metadata(&full).is_ok() {
            aside(&full).map_err(failed)?;
        }
        let mut out = OpenOptions::new().write(true).create_new(true).open(&full).map_err(failed)?;
        self.made.push((rel, 0));
        let size = self.copy(data, &mut out)?;
        if let Some(last) = self.made.last_mut() {
            last.1 = size;
        }
        Ok(())
    }

    fn copy(&mut self, data: &mut dyn Read, out: &mut File) -> Result<u64, TaskError> {
        let (mut buf, mut size) = (vec![0; 64 * 1024], 0);
        loop {
            self.meter.check().map_err(failed)?;
            let read = data.read(&mut buf).map_err(failed)?;
            if read == 0 {
                return Ok(size);
            }
            self.written += read as u64;
            if let Some(limit) = self.limit.filter(|&limit| self.written > limit) {
                return Err(over_limit(limit));
            }
            out.write_all(&buf[..read]).map_err(failed)?;
            size += read as u64;
        }
    }

    fn dirs(&self, rel: &Path) -> Result<(), TaskError> {
        let mut at = self.meter.folder().to_path_buf();
        for part in rel.components() {
            let Component::Normal(part) = part else { return Err(unsafe_entry(rel.display().to_string())) };
            at.push(part);
            match fs::symlink_metadata(&at) {
                Ok(meta) if is_link(&meta) => return Err(unsafe_entry(format!("{} is a link", at.display()))),
                Ok(meta) if meta.is_dir() => continue,
                Ok(_) => aside(&at).map_err(failed)?,
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(failed(e)),
            }
            fs::create_dir(&at).map_err(failed)?;
        }
        Ok(())
    }

    pub(crate) fn finish(self) -> Vec<FileEntry> {
        self.made.into_iter().map(|(path, size)| crate::entry(path, size, StepId::Extract)).collect()
    }

    pub(crate) fn abort(self) {
        for (path, _) in self.made {
            _ = fs::remove_file(self.meter.folder().join(path));
        }
    }
}

fn aside(path: &Path) -> io::Result<()> {
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let ext = path.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    let mut n = 1;
    loop {
        let to = path.with_file_name(format!("{stem}_{n}{ext}"));
        if fs::symlink_metadata(&to).is_err() {
            return fs::rename(path, to);
        }
        n += 1;
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::safe;

    #[test]
    fn entries_stay_in_their_folder() {
        assert_eq!(safe("a/./b\\c.txt").unwrap(), Some(PathBuf::from("a").join("b").join("c.txt")));
        assert_eq!(safe("x/@PaxHeader").unwrap(), None);
        for bad in ["../x", "a/../../x", "/etc/passwd", "\\x", "C:\\x", "c:x"] {
            assert!(safe(bad).is_err(), "{bad}");
        }
    }
}
