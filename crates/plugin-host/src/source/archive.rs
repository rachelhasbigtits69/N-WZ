//! Unpacks plugin archives (zip or tar, maybe gzipped) under size limits counted while writing. `plugin`: unpacks and
//! moves the picked plugin into staging; `roots`: finds manifests; `unpack`: removes a refused folder, also used by
//! fuzzing; `safe`: rejects absolute, drive-letter and `..` paths; links are never written.

use std::collections::VecDeque;
use std::fs::{self, File};
use std::io::{self, Cursor, Read};
use std::path::{Path, PathBuf};

use flate2::read::GzDecoder;
use rmlx_plugin_api::manifest::Manifest;
use rmlx_tools::files;
use tar::EntryType;
use zip::ZipArchive;

use crate::lifecycle::{Error, MANIFEST};
use crate::runtime::WASM;

pub(crate) const MAX_ARCHIVE: usize = 16 * 1024 * 1024;
const MAX_UNPACKED: u64 = 48 * 1024 * 1024;
const MAX_ENTRIES: usize = 512;

const DEPTH: usize = 3;

pub(crate) async fn plugin(bytes: Vec<u8>, pick: Option<&str>, stage: &Path) -> Result<Manifest, Error> {
    let (pick, stage) = (pick.map(str::to_owned), stage.to_owned());
    tokio::task::spawn_blocking(move || {
        let unpacked = stage.join("archive");
        unpack(&bytes, &unpacked)?;
        let (mut found, mut unreadable) = (Vec::new(), None);
        for root in roots(&unpacked)? {
            let text = fs::read_to_string(root.join(MANIFEST))?;
            match Manifest::parse(&text) {
                Ok(manifest) => found.push((root, manifest)),
                Err(e) => {
                    tracing::warn!("skipping {} in a plugin archive: {e}", root.display());
                    unreadable = Some(e);
                }
            }
        }
        found.sort_by(|a, b| a.1.name.cmp(&b.1.name));
        let (root, manifest) = match (pick, found.len()) {
            (_, 0) => {
                let why = unreadable.map_or_else(String::new, |e| format!(": {e}"));
                return Err(Error::Refused(format!("no readable {MANIFEST} in the archive{why}")));
            }
            (Some(pick), _) => found
                .into_iter()
                .find(|(_, manifest)| manifest.name == pick)
                .ok_or_else(|| Error::Refused(format!("{pick} is not in that archive")))?,
            (None, 1) => found.remove(0),
            (None, _) => return Err(Error::Choose(found.into_iter().map(|(_, manifest)| manifest.name).collect())),
        };
        let wasm = [root.join(WASM), root.join(format!("{}.wasm", manifest.name))]
            .into_iter()
            .find(|path| path.is_file())
            .ok_or_else(|| Error::Refused(format!("{0} has no {WASM} or {0}.wasm", manifest.name)))?;
        let folder = stage.join("plugin");
        fs::create_dir(&folder)?;
        fs::rename(root.join(MANIFEST), folder.join(MANIFEST))?;
        fs::rename(wasm, folder.join(WASM))?;
        Ok(manifest)
    })
    .await
    .map_err(|e| Error::Failed(e.to_string()))?
}

fn roots(folder: &Path) -> Result<Vec<PathBuf>, Error> {
    let mut found = Vec::new();
    let mut queue = VecDeque::from([(folder.to_path_buf(), 0)]);
    while let Some((current, depth)) = queue.pop_front() {
        if current.join(MANIFEST).is_file() {
            found.push(current);
            continue;
        }
        if depth >= DEPTH {
            continue;
        }
        let mut children = Vec::new();
        for entry in fs::read_dir(&current)? {
            let path = entry?.path();
            let hidden =
                path.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with('.') || n.starts_with("__"));
            if path.is_dir() && !hidden {
                children.push(path);
            }
        }
        children.sort();
        queue.extend(children.into_iter().map(|child| (child, depth + 1)));
    }
    if found.is_empty() {
        return Err(Error::Refused("no plugin.toml found in the archive; a plugin must ship a manifest".into()));
    }
    Ok(found)
}

pub fn unpack(bytes: &[u8], into: &Path) -> Result<(), Error> {
    if bytes.len() > MAX_ARCHIVE {
        return Err(Error::Refused(format!("archive is {} bytes, the limit is {MAX_ARCHIVE}", bytes.len())));
    }
    fs::create_dir(into)?;
    let mut out = Out { into, entries: 0, written: 0 };
    let unpacked = match bytes {
        [b'P', b'K', 3, 4, ..] | [b'P', b'K', 5, 6, ..] => zip(bytes, &mut out),
        [0x1f, 0x8b, ..] => tar(GzDecoder::new(bytes).take(2 * MAX_UNPACKED), &mut out),
        _ if bytes.get(257..262) == Some(b"ustar") => tar(bytes, &mut out),
        _ => Err(Error::Refused("not a zip or tar archive".into())),
    };
    if unpacked.is_err() {
        let _ = fs::remove_dir_all(into);
    }
    unpacked
}

fn zip(bytes: &[u8], out: &mut Out<'_>) -> Result<(), Error> {
    let mut zip = ZipArchive::new(Cursor::new(bytes)).map_err(failed)?;
    if zip.len() > MAX_ENTRIES {
        return Err(Error::Refused(format!("archive has {} entries, the limit is {MAX_ENTRIES}", zip.len())));
    }
    for i in 0..zip.len() {
        let entry = zip.by_index(i).map_err(failed)?;
        let name = entry.name().map_err(failed)?.into_owned();
        if entry.is_symlink() {
            return Err(Error::Refused(format!("archive contains a symlink: {name}")));
        }
        if entry.is_dir() { out.dir(&name)? } else { out.file(&name, entry)? }
    }
    Ok(())
}

fn tar(input: impl Read, out: &mut Out<'_>) -> Result<(), Error> {
    let mut archive = tar::Archive::new(input);
    for entry in archive.entries()? {
        let entry = entry?;
        let name = String::from_utf8_lossy(&entry.path_bytes()).into_owned();
        match entry.header().entry_type() {
            EntryType::Regular | EntryType::Continuous => out.file(&name, entry)?,
            EntryType::Directory => out.dir(&name)?,
            EntryType::XGlobalHeader | EntryType::XHeader => {}
            EntryType::Symlink | EntryType::Link => {
                return Err(Error::Refused(format!("archive contains a link: {name}")));
            }
            _ => return Err(Error::Refused(format!("archive contains {name}, not a plain file"))),
        }
    }
    Ok(())
}

struct Out<'a> {
    into: &'a Path,
    entries: usize,
    written: u64,
}

impl Out<'_> {
    fn entry(&mut self, raw: &str) -> Result<PathBuf, Error> {
        self.entries += 1;
        if self.entries > MAX_ENTRIES {
            return Err(Error::Refused(format!("archive has more than the limit of {MAX_ENTRIES} entries")));
        }
        safe(self.into, raw)
    }

    fn dir(&mut self, raw: &str) -> Result<(), Error> {
        Ok(fs::create_dir_all(self.entry(raw)?)?)
    }

    fn file(&mut self, raw: &str, body: impl Read) -> Result<(), Error> {
        let path = self.entry(raw)?;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut file = File::create_new(&path)?;
        let left = MAX_UNPACKED - self.written;
        self.written += io::copy(&mut body.take(left + 1), &mut file)?;
        if self.written > MAX_UNPACKED {
            return Err(Error::Refused(format!("archive unpacks to more than the limit of {MAX_UNPACKED} bytes")));
        }
        Ok(())
    }
}

fn safe(into: &Path, raw: &str) -> Result<PathBuf, Error> {
    let text = raw.replace('\\', "/");
    if text.starts_with(['/', '~']) {
        return Err(Error::Refused(format!("archive member has an absolute path: {raw}")));
    }
    if text.as_bytes().get(1) == Some(&b':') {
        return Err(Error::Refused(format!("archive member has a drive letter: {raw}")));
    }
    let mut path = into.to_path_buf();
    for part in text.split('/') {
        match part {
            "" | "." => {}
            ".." => return Err(Error::Refused(format!("archive member escapes the target folder: {raw}"))),
            _ => path.push(files::name(part)),
        }
    }
    Ok(path)
}

fn failed(error: zip::result::ZipError) -> Error {
    Error::Failed(format!("unreadable zip: {error}"))
}

#[cfg(test)]
mod tests;
