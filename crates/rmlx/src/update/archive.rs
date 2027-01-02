//! Takes only the binary out of a release archive, to a fixed path, so no entry name becomes a path. `extract`: zip or
//! tar.gz, size-capped, removed on failure.

use std::fs::File;
use std::io::{self, Read};
use std::path::Path;

use flate2::read::GzDecoder;
use rmlx_types::UpdateError;
use tar::EntryType;
use zip::ZipArchive;

use super::BIN;

fn is_bin(name: &[u8]) -> bool {
    name.strip_prefix(b"./").unwrap_or(name) == BIN.as_bytes()
}

pub(super) fn extract(from: &Path, zip: bool, to: &Path, cap: u64) -> Result<(), UpdateError> {
    let archive = File::open(from).map_err(|_| UpdateError::Archive)?;
    let copied = if zip { from_zip(archive, to, cap) } else { from_tar(archive, to, cap) };
    if copied.is_err() {
        let _ = std::fs::remove_file(to);
    }
    copied.map_err(|_| UpdateError::Archive)
}

fn from_zip(archive: File, to: &Path, cap: u64) -> io::Result<()> {
    let mut zip = ZipArchive::new(archive).map_err(io::Error::other)?;
    for i in 0..zip.len() {
        let entry = zip.by_index(i).map_err(io::Error::other)?;
        if is_bin(entry.name_raw()) {
            if entry.is_symlink() || !entry.is_file() {
                return Err(io::Error::other("not a plain file"));
            }
            return write(entry, to, cap);
        }
    }
    Err(io::Error::other("no binary"))
}

fn from_tar(archive: File, to: &Path, cap: u64) -> io::Result<()> {
    let mut tar = tar::Archive::new(GzDecoder::new(archive).take(2 * cap));
    for entry in tar.entries()? {
        let entry = entry?;
        if is_bin(&entry.path_bytes()) {
            if !matches!(entry.header().entry_type(), EntryType::Regular | EntryType::Continuous) {
                return Err(io::Error::other("not a plain file"));
            }
            return write(entry, to, cap);
        }
    }
    Err(io::Error::other("no binary"))
}

fn write(entry: impl Read, to: &Path, cap: u64) -> io::Result<()> {
    let mut file = File::create(to)?;
    if io::copy(&mut entry.take(cap + 1), &mut file)? > cap {
        return Err(io::Error::other("too large"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(std::fs::Permissions::from_mode(0o755))?;
    }
    file.sync_all()
}
