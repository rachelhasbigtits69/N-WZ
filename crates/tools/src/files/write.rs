//! Creating, hard-linking and removing files inside a task folder, never through a link. `create`, `link`, `remove`:
//! the public operations; Linux walks folder descriptors, other systems check each path part.

use std::fs::File;
use std::io;
use std::path::Path;

use super::beneath::{refused, relative};

pub fn create(root: &Path, path: &Path, append: bool) -> io::Result<File> {
    let rel = relative(root, path)?;
    #[cfg(target_os = "linux")]
    let file = linux::create(root, &rel, append)?;
    #[cfg(not(target_os = "linux"))]
    let file = portable::create(root, &rel, append)?;
    if !file.metadata()?.is_file() {
        return Err(refused(path));
    }
    Ok(file)
}

pub fn link(root: &Path, from: &Path, to: &Path) -> io::Result<()> {
    let (from, to) = (relative(root, from)?, relative(root, to)?);
    #[cfg(target_os = "linux")]
    return linux::hard_link(root, &from, &to);
    #[cfg(not(target_os = "linux"))]
    portable::hard_link(root, &from, &to)
}

pub fn remove(root: &Path, path: &Path) -> io::Result<()> {
    let rel = relative(root, path)?;
    #[cfg(target_os = "linux")]
    return linux::remove(root, &rel);
    #[cfg(not(target_os = "linux"))]
    portable::remove(root, &rel)
}

#[cfg(target_os = "linux")]
mod linux {
    use std::ffi::OsStr;
    use std::fs::File;
    use std::io;
    use std::os::fd::{AsRawFd, OwnedFd};
    use std::path::Path;

    use rustix::fs::{AtFlags, FileType, Mode, OFlags, linkat, mkdirat, open, openat, statat, unlinkat};
    use rustix::io::Errno;

    fn parent<'a>(root: &Path, rel: &'a Path, make: bool) -> io::Result<(OwnedFd, &'a OsStr)> {
        let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let mut dir = open(root, OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC, Mode::empty())?;
        let mut parts: Vec<&OsStr> = rel.iter().collect();
        let name = parts.pop().ok_or_else(|| super::refused(rel))?;
        for part in parts {
            if make {
                match mkdirat(&dir, part, Mode::from_raw_mode(0o700)) {
                    Ok(()) | Err(Errno::EXIST) => {}
                    Err(e) => return Err(e.into()),
                }
            }
            dir = openat(&dir, part, flags, Mode::empty()).map_err(|e| link(e, rel))?;
        }
        Ok((dir, name))
    }

    fn link(e: Errno, rel: &Path) -> io::Error {
        if e == Errno::LOOP { super::refused(rel) } else { e.into() }
    }

    pub(super) fn create(root: &Path, rel: &Path, append: bool) -> io::Result<File> {
        let (dir, name) = parent(root, rel, true)?;
        let mut flags = OFlags::WRONLY | OFlags::CREATE | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
        if append {
            flags |= OFlags::APPEND;
        } else {
            match unlinkat(&dir, name, AtFlags::empty()) {
                Ok(()) | Err(Errno::NOENT) => {}
                Err(e) => return Err(e.into()),
            }
            flags |= OFlags::EXCL;
        }
        let fd = openat(&dir, name, flags, Mode::from_raw_mode(0o600)).map_err(|e| link(e, rel))?;
        Ok(File::from(fd))
    }

    pub(super) fn hard_link(root: &Path, from: &Path, to: &Path) -> io::Result<()> {
        let (from_dir, from_name) = parent(root, from, false)?;
        let (to_dir, to_name) = parent(root, to, true)?;
        Ok(linkat(&from_dir, from_name, &to_dir, to_name, AtFlags::empty())?)
    }

    pub(super) fn remove(root: &Path, rel: &Path) -> io::Result<()> {
        let (dir, name) = parent(root, rel, false)?;
        if FileType::from_raw_mode(statat(&dir, name, AtFlags::SYMLINK_NOFOLLOW)?.st_mode) == FileType::Directory {
            return std::fs::remove_dir_all(Path::new(&format!("/proc/self/fd/{}", dir.as_raw_fd())).join(name));
        }
        Ok(unlinkat(&dir, name, AtFlags::empty())?)
    }
}

#[cfg(not(target_os = "linux"))]
mod portable {
    use std::fs::{self, File, OpenOptions};
    use std::io;
    use std::path::Path;

    use super::super::is_link;
    use super::refused;

    fn check(root: &Path, rel: &Path) -> io::Result<()> {
        let mut at = root.to_owned();
        for part in rel {
            at.push(part);
            match fs::symlink_metadata(&at) {
                Ok(meta) if is_link(&meta) => return Err(refused(rel)),
                Ok(_) => {}
                Err(e) if e.kind() == io::ErrorKind::NotFound => break,
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }

    pub(super) fn create(root: &Path, rel: &Path, append: bool) -> io::Result<File> {
        check(root, rel)?;
        let at = root.join(rel);
        if let Some(parent) = at.parent() {
            fs::create_dir_all(parent)?;
        }
        let exists = at.exists();
        if exists && !append {
            fs::remove_file(&at)?;
        }
        let mut options = OpenOptions::new();
        if exists && append {
            options.append(true);
        } else {
            options.write(true).create_new(true);
        }
        options.open(&at)
    }

    pub(super) fn hard_link(root: &Path, from: &Path, to: &Path) -> io::Result<()> {
        check(root, from)?;
        check(root, to)?;
        let at = root.join(to);
        if let Some(parent) = at.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::hard_link(root.join(from), at)
    }

    pub(super) fn remove(root: &Path, rel: &Path) -> io::Result<()> {
        check(root, rel)?;
        let at = root.join(rel);
        if fs::symlink_metadata(&at)?.is_dir() { fs::remove_dir_all(&at) } else { fs::remove_file(&at) }
    }
}
