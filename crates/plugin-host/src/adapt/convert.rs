//! Converts core types to and from their WIT records and puts task files behind handles. `answer`, `task_error`:
//! plugin results as task errors; `source`: sources a plugin may see; `hand_over`: opens task files, needs `fs:task`;
//! `made`: accepts only regular files inside the task folder, reached through no link.

use std::path::{Component, Path, PathBuf};

use rmlx_plugin_api::host::fs::{Folder, Mode};
use rmlx_plugin_api::host::types::{self as wit, ErrorKind, FileHandle};
use rmlx_tools::files;
use rmlx_types::names::{is_archive, is_volume};
use rmlx_types::{
    Accept, ArchiveFormat, DirectFile, FileEntry, FileKind, FileSet, Hit, Link, LinkKind, Resolution, Resolved,
    SearchKind, Secret, Source, TaskError,
};

use crate::host::{Open, State, refused};

pub(super) fn answer<T>(call: Result<Result<T, wit::Error>, wit::Error>) -> Result<T, TaskError> {
    call.and_then(|answer| answer).map_err(task_error)
}

fn task_error(error: wit::Error) -> TaskError {
    match error.kind {
        ErrorKind::Cancelled => TaskError::Cancelled,
        _ => TaskError::Failed { key: error.key, args: error.args, detail: error.detail, links: Vec::new() },
    }
}

pub(super) fn accept(priority: Option<Option<u8>>) -> Accept {
    priority.flatten().map_or(Accept::No, Accept::Yes)
}

pub(super) fn source(source: &Source) -> Option<wit::Source> {
    Some(match source {
        Source::Url(url) => wit::Source::Url(url.expose().to_owned()),
        Source::Magnet(magnet) => wit::Source::Magnet(magnet.clone()),
        Source::TorrentFile(bytes) => wit::Source::Torrent(bytes.clone()),
        Source::NzbFile(bytes) => wit::Source::Nzb(bytes.clone()),
        _ => return None,
    })
}

pub(super) fn resolution(resolution: wit::Resolution) -> Resolution {
    let resolved = match resolution.resolved {
        wit::Resolved::Direct(files) => Resolved::Direct(files.into_iter().map(direct).collect()),
        wit::Resolved::Magnet(magnet) => Resolved::Magnet(magnet),
        wit::Resolved::Torrent(bytes) => Resolved::Torrent(bytes),
        wit::Resolved::Nzb(bytes) => Resolved::Nzb(bytes),
        wit::Resolved::Folder(links) => Resolved::Folder(links.into_iter().map(Secret::new).collect()),
    };
    Resolution { resolved, release: resolution.release }
}

fn direct(file: wit::DirectFile) -> DirectFile {
    DirectFile {
        url: Secret::new(file.url),
        headers: file.headers.into_iter().map(|(name, value)| (name, Secret::new(value))).collect(),
        name: file.name,
        size: file.size,
        path: file.path,
    }
}

pub(super) fn link(link: wit::Link) -> Link {
    let kind = match link.kind {
        wit::LinkKind::Cloud => LinkKind::Cloud,
        wit::LinkKind::Mega => LinkKind::Mega,
        wit::LinkKind::Index => LinkKind::Index,
        wit::LinkKind::View => LinkKind::View,
        wit::LinkKind::Telegram => LinkKind::Telegram,
    };
    Link { name: link.name, url: link.url, kind, size: link.size }
}

pub(super) fn search_kind(kind: wit::SearchKind) -> SearchKind {
    match kind {
        wit::SearchKind::Torrent => SearchKind::Torrent,
        wit::SearchKind::Nzb => SearchKind::Nzb,
        wit::SearchKind::Drive => SearchKind::Drive,
    }
}

pub(super) fn wit_search_kind(kind: SearchKind) -> wit::SearchKind {
    match kind {
        SearchKind::Torrent => wit::SearchKind::Torrent,
        SearchKind::Nzb => wit::SearchKind::Nzb,
        SearchKind::Drive => wit::SearchKind::Drive,
    }
}

pub(super) fn hit(hit: wit::Hit) -> Hit {
    let magnet = hit.link.starts_with("magnet:").then(|| hit.link.clone());
    Hit { name: hit.name, link: hit.link, size: hit.size, seeders: hit.seeders, magnet, ..Hit::default() }
}

pub(super) fn format(format: wit::ArchiveFormat) -> ArchiveFormat {
    match format {
        wit::ArchiveFormat::Zip => ArchiveFormat::Zip,
        wit::ArchiveFormat::SevenZ => ArchiveFormat::SevenZ,
        wit::ArchiveFormat::Tar => ArchiveFormat::Tar,
        wit::ArchiveFormat::TarGz => ArchiveFormat::TarGz,
        wit::ArchiveFormat::TarXz => ArchiveFormat::TarXz,
        wit::ArchiveFormat::TarZst => ArchiveFormat::TarZst,
    }
}

pub(super) fn wit_format(format: ArchiveFormat) -> wit::ArchiveFormat {
    match format {
        ArchiveFormat::Zip => wit::ArchiveFormat::Zip,
        ArchiveFormat::SevenZ => wit::ArchiveFormat::SevenZ,
        ArchiveFormat::Tar => wit::ArchiveFormat::Tar,
        ArchiveFormat::TarGz => wit::ArchiveFormat::TarGz,
        ArchiveFormat::TarXz => wit::ArchiveFormat::TarXz,
        ArchiveFormat::TarZst => wit::ArchiveFormat::TarZst,
    }
}

pub(super) fn wit_path(path: &Path) -> String {
    let parts = path.components().filter_map(|part| match part {
        Component::Normal(name) => Some(name.to_string_lossy()),
        _ => None,
    });
    parts.collect::<Vec<_>>().join("/")
}

pub(super) const NO_HANDLE: FileHandle = FileHandle::MAX;

pub(super) fn hand_over(state: &mut State, entries: &[FileEntry]) -> wasmtime::Result<Vec<wit::TaskFile>> {
    let folder = state.root(Folder::Task)?;
    let mut out = Vec::with_capacity(entries.len());
    for entry in entries {
        let file =
            files::beneath(&folder, &entry.path).map_err(|e| refused(format!("{}: {e}", entry.path.display())))?;
        let open = Open { file, path: folder.join(&entry.path), folder: Some(Folder::Task), mode: Mode::Read };
        let handle = state.files.insert(open);
        out.push(wit::TaskFile { file: handle, path: wit_path(&entry.path), size: entry.size });
    }
    Ok(out)
}

pub(super) fn made(folder: &Path, made: Vec<wit::TaskFile>) -> Result<FileSet, TaskError> {
    let entry = |file: wit::TaskFile| {
        let path = PathBuf::from(&file.path);
        let opened = files::beneath(folder, &path).and_then(|opened| opened.metadata());
        let size = opened.map_err(|e| task_error(refused(format!("{}: {e}", file.path))))?.len();
        let name = path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
        let kind = if is_archive(&name) || is_volume(&name) { FileKind::Archive } else { FileKind::Other };
        Ok(FileEntry::new(path, size, kind))
    };
    made.into_iter().map(entry).collect::<Result<Vec<_>, _>>().map(FileSet::from)
}
