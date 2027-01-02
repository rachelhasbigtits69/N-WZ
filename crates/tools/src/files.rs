//! Safe handling of files from tools and outside: never follow links out of a task folder. `free_space`: bytes free on
//! a disk; `is_link`: the one link test, including Windows reparse points.

mod beneath;
mod name;
mod walk;
mod write;

use std::fs::Metadata;
use std::path::Path;

pub use beneath::beneath;
pub use name::{folder, name};
pub use walk::walk;
pub use write::{create, link, remove};

#[must_use]
pub fn free_space(path: &Path) -> Option<u64> {
    let path = std::path::absolute(path).unwrap_or_else(|_| path.to_owned());
    let disks = sysinfo::Disks::new_with_refreshed_list().ok()?;
    let disk = disks.iter().filter(|d| path.starts_with(d.mount_point()));
    disk.max_by_key(|d| d.mount_point().as_os_str().len()).map(sysinfo::Disk::available_space)
}

#[must_use]
pub fn is_link(meta: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return true;
        }
    }
    meta.file_type().is_symlink()
}

#[cfg(test)]
mod tests;
