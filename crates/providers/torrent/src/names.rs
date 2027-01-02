//! Files of a torrent whose names Windows can't store, such as `a:b` or `NUL.txt`, kept under safe ones. `stored`: each
//! file's path on disk; `safe`: the renaming, two files never sharing a path; `SafeNames`, `Stored`: librqbit's file
//! storage with those paths.

use std::collections::HashSet;
use std::io::IoSlice;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use librqbit::storage::filesystem::FilesystemStorageFactory;
use librqbit::storage::{BoxStorageFactory, StorageFactory, StorageFactoryExt, TorrentStorage};
use librqbit::{ManagedTorrentShared, TorrentMetadata, ValidatedTorrentMetaV1Info};
use rmlx_tools::files;

pub(crate) fn stored<B: AsRef<[u8]>>(info: &ValidatedTorrentMetaV1Info<B>) -> Vec<PathBuf> {
    if cfg!(windows) {
        safe(info.iter_file_details().map(|f| f.filename.iter_components().map(|part| files::name(&part)).collect()))
    } else {
        info.iter_file_details().map(|f| f.filename.to_pathbuf()).collect()
    }
}

fn safe(paths: impl Iterator<Item = PathBuf>) -> Vec<PathBuf> {
    let mut taken = HashSet::new();
    let unique = |(index, path): (usize, PathBuf)| {
        if taken.insert(path.to_string_lossy().to_lowercase()) {
            return path;
        }
        let renamed =
            path.with_file_name(format!("{index}-{}", path.file_name().unwrap_or_default().to_string_lossy()));
        taken.insert(renamed.to_string_lossy().to_lowercase());
        renamed
    };
    paths.enumerate().map(unique).collect()
}

#[derive(Clone, Copy)]
pub(crate) struct SafeNames;

impl StorageFactory for SafeNames {
    type Storage = Stored;

    fn create(&self, shared: &ManagedTorrentShared, metadata: &TorrentMetadata) -> anyhow::Result<Stored> {
        let files = FilesystemStorageFactory::default().create(shared, metadata)?;
        Ok(Stored { files: Box::new(files), names: stored(&metadata.info).into() })
    }

    fn clone_box(&self) -> BoxStorageFactory {
        self.boxed()
    }
}

pub(crate) struct Stored {
    files: Box<dyn TorrentStorage>,
    names: Arc<[PathBuf]>,
}

impl TorrentStorage for Stored {
    fn init(&mut self, shared: &ManagedTorrentShared, metadata: &TorrentMetadata) -> anyhow::Result<()> {
        let mut file_infos = metadata.file_infos.clone();
        for (file, name) in file_infos.iter_mut().zip(self.names.iter()) {
            file.relative_filename.clone_from(name);
        }
        let renamed = TorrentMetadata {
            info: metadata.info.clone(),
            torrent_bytes: metadata.torrent_bytes.clone(),
            info_bytes: metadata.info_bytes.clone(),
            file_infos,
        };
        self.files.init(shared, &renamed)
    }

    fn pread_exact(&self, file_id: usize, offset: u64, buf: &mut [u8]) -> anyhow::Result<()> {
        self.files.pread_exact(file_id, offset, buf)
    }

    fn pwrite_all(&self, file_id: usize, offset: u64, buf: &[u8]) -> anyhow::Result<()> {
        self.files.pwrite_all(file_id, offset, buf)
    }

    fn pwrite_all_vectored(&self, file_id: usize, offset: u64, bufs: [IoSlice<'_>; 2]) -> anyhow::Result<usize> {
        self.files.pwrite_all_vectored(file_id, offset, bufs)
    }

    fn remove_file(&self, file_id: usize, filename: &Path) -> anyhow::Result<()> {
        self.files.remove_file(file_id, self.names.get(file_id).map_or(filename, PathBuf::as_path))
    }

    fn remove_directory_if_empty(&self, path: &Path) -> anyhow::Result<()> {
        let path: PathBuf = path.iter().map(|part| files::name(&part.to_string_lossy())).collect();
        self.files.remove_directory_if_empty(&path)
    }

    fn ensure_file_length(&self, file_id: usize, length: u64) -> anyhow::Result<()> {
        self.files.ensure_file_length(file_id, length)
    }

    fn take(&self) -> anyhow::Result<Box<dyn TorrentStorage>> {
        Ok(Box::new(Self { files: self.files.take()?, names: Arc::clone(&self.names) }))
    }
}

#[cfg(test)]
mod tests {
    use super::safe;

    #[test]
    fn two_files_never_share_a_path() {
        let paths = ["d/A.txt", "d/a.txt", "e/a.txt"].map(Into::into);
        assert_eq!(safe(paths.into_iter()), ["d/A.txt", "d/1-a.txt", "e/a.txt"].map(std::path::PathBuf::from));
    }
}
