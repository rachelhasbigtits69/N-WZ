//! `beneath`: opens a regular file for reading inside a root, never through a link; Linux uses `openat2`, elsewhere a
//! portable check.

use std::fs::{self, File, OpenOptions};
use std::io;
use std::path::{Component, Path, PathBuf};

use super::is_link;

pub fn beneath(root: &Path, path: &Path) -> io::Result<File> {
    let rel = relative(root, path)?;
    #[cfg(target_os = "linux")]
    match linux(root, &rel) {
        Err(e) if e.raw_os_error() == Some(rustix::io::Errno::NOSYS.raw_os_error()) => {}
        opened => return regular(opened?, path),
    }
    regular(portable(root, &rel)?, path)
}

pub(super) fn refused(path: &Path) -> io::Error {
    let why = format!("{} is outside the task folder, behind a link or not a file", path.display());
    io::Error::new(io::ErrorKind::PermissionDenied, why)
}

pub(super) fn relative(root: &Path, path: &Path) -> io::Result<PathBuf> {
    let rel = if path.is_absolute() { path.strip_prefix(root).map_err(|_| refused(path))? } else { path };
    if rel.as_os_str().is_empty() || !rel.components().all(|c| matches!(c, Component::Normal(_))) {
        return Err(refused(path));
    }
    Ok(rel.to_owned())
}

fn regular(file: File, path: &Path) -> io::Result<File> {
    let meta = file.metadata()?;
    if is_link(&meta) || !meta.is_file() {
        return Err(refused(path));
    }
    Ok(file)
}

#[cfg(target_os = "linux")]
fn linux(root: &Path, rel: &Path) -> io::Result<File> {
    use rustix::fs::{Mode, OFlags, ResolveFlags, open, openat2};
    let dir = open(root, OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC, Mode::empty())?;
    let resolve = ResolveFlags::BENEATH | ResolveFlags::NO_SYMLINKS;
    let fd = openat2(&dir, rel, OFlags::RDONLY | OFlags::CLOEXEC, Mode::empty(), resolve)?;
    Ok(File::from(fd))
}

fn portable(root: &Path, rel: &Path) -> io::Result<File> {
    let mut at = root.to_owned();
    for part in rel.components() {
        at.push(part);
        if is_link(&fs::symlink_metadata(&at)?) {
            return Err(refused(rel));
        }
    }
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::custom_flags(&mut options, rustix::fs::OFlags::NOFOLLOW.bits() as i32);
    #[cfg(windows)]
    {
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        std::os::windows::fs::OpenOptionsExt::custom_flags(&mut options, FILE_FLAG_OPEN_REPARSE_POINT);
    }
    options.open(&at)
}
