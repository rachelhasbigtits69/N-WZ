//! The `fs` import: files in the task folder or plugin data folder through handles. `open`, `read`, `write`, `close`,
//! `list`, `remove`: the calls; `root`: granted folder; `inside`, `create`: relative plain names only, never through a
//! link.

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};

use rmlx_plugin_api::host::fs::{self as wfs, Entry, Folder, Mode};
use rmlx_plugin_api::host::types::{Error, ErrorKind, FileHandle};
use rmlx_tools::files;

use super::{Open, State, error, failed, refused};

const READ: u32 = 1 << 20;

type Answer<T> = wasmtime::Result<Result<T, Error>>;

impl wfs::Host for State {
    async fn open(&mut self, folder: Folder, path: String, mode: Mode) -> Answer<FileHandle> {
        Ok(self.open_file(folder, &path, mode))
    }

    async fn read(&mut self, file: FileHandle, max: u32) -> Answer<Vec<u8>> {
        Ok(self.files.get(file).and_then(|open| {
            if open.mode != Mode::Read {
                return Err(refused(format!("file handle {file} is not open for reading")));
            }
            let mut buf = vec![0; max.min(READ) as usize];
            let n = open.file.read(&mut buf).map_err(io)?;
            buf.truncate(n);
            Ok(buf)
        }))
    }

    async fn write(&mut self, file: FileHandle, data: Vec<u8>) -> Answer<()> {
        Ok(self.files.get(file).and_then(|open| {
            if open.mode == Mode::Read {
                return Err(refused(format!("file handle {file} is not open for writing")));
            }
            open.file.write_all(&data).map_err(io)
        }))
    }

    async fn close(&mut self, file: FileHandle) -> wasmtime::Result<()> {
        self.files.close(file);
        Ok(())
    }

    async fn list(&mut self, folder: Folder, path: String) -> Answer<Vec<Entry>> {
        Ok(self.root(folder).and_then(|root| list(&inside(&root, &path)?)))
    }

    async fn remove(&mut self, folder: Folder, path: String) -> Answer<()> {
        Ok(self.root(folder).and_then(|root| {
            if inside(&root, &path)? == root {
                return Err(refused("the folder itself can't be removed"));
            }
            files::remove(&root, Path::new(&path)).map_err(io)
        }))
    }
}

impl State {
    pub(crate) fn root(&self, folder: Folder) -> Result<PathBuf, Error> {
        if !self.plugin.grants.folder(folder) {
            let permission = if folder == Folder::Task { "fs:task" } else { "fs:plugin-data" };
            return Err(refused(format!("{permission} is not granted")));
        }
        let root = match folder {
            Folder::Task => {
                self.task.as_ref().map(|ctx| ctx.folder.clone()).ok_or_else(|| refused("no task folder"))?
            }
            Folder::PluginData => {
                fs::create_dir_all(&self.plugin.data).map_err(io)?;
                self.plugin.data.clone()
            }
        };
        std::path::absolute(root).map_err(io)
    }

    fn open_file(&mut self, folder: Folder, path: &str, mode: Mode) -> Result<FileHandle, Error> {
        let root = self.root(folder)?;
        let at = inside(&root, path)?;
        let file = match mode {
            Mode::Read => files::beneath(&root, Path::new(path)).map_err(io)?,
            Mode::Write | Mode::Append => create(&root, path, mode)?,
        };
        Ok(self.files.insert(Open { file, path: at, folder: Some(folder), mode }))
    }
}

fn inside(root: &Path, path: &str) -> Result<PathBuf, Error> {
    let rel = Path::new(path);
    if !rel.components().all(|part| matches!(part, Component::Normal(_))) {
        return Err(refused(format!("{path:?} leaves the folder")));
    }
    let mut at = root.to_owned();
    for part in rel.components() {
        at.push(part);
        match fs::symlink_metadata(&at) {
            Ok(meta) if files::is_link(&meta) => return Err(refused(format!("{path:?} goes through a link"))),
            Ok(_) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => break,
            Err(e) => return Err(io(e)),
        }
    }
    Ok(root.join(rel))
}

fn create(root: &Path, path: &str, mode: Mode) -> Result<File, Error> {
    let named = Path::new(path).iter().all(|part| part.to_str().is_some_and(|part| files::name(part) == part));
    if path.is_empty() || !named {
        return Err(refused(format!("{path:?} is not a safe file name")));
    }
    files::create(root, Path::new(path), mode == Mode::Append).map_err(io)
}

fn list(dir: &Path) -> Result<Vec<Entry>, Error> {
    let mut entries = Vec::new();
    for entry in fs::read_dir(dir).map_err(io)? {
        let entry = entry.map_err(io)?;
        let meta = fs::symlink_metadata(entry.path()).map_err(io)?;
        if !files::is_link(&meta) {
            let name = entry.file_name().to_string_lossy().into_owned();
            entries.push(Entry { name, size: meta.len(), dir: meta.is_dir() });
        }
    }
    entries.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(entries)
}

fn io(e: io::Error) -> Error {
    match e.kind() {
        io::ErrorKind::NotFound => error(ErrorKind::NotFound, "plugin_failed", e.to_string()),
        io::ErrorKind::PermissionDenied => refused(e.to_string()),
        _ => failed(e.to_string()),
    }
}
