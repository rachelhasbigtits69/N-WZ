//! tar extraction, plain or compressed. `extract`: checks each entry as it streams; a link refuses the archive and
//! what was written is removed.

use std::io::Read;

use rmlx_types::TaskError;
use tar::{Archive, EntryType};

use super::Guard;
use crate::{failed, unsafe_entry};

pub(super) fn extract(input: impl Read, guard: &mut Guard<'_>) -> Result<(), TaskError> {
    let mut archive = Archive::new(input);
    for entry in archive.entries().map_err(failed)? {
        let mut entry = entry.map_err(failed)?;
        let name = String::from_utf8_lossy(&entry.path_bytes()).into_owned();
        match entry.header().entry_type() {
            EntryType::Regular | EntryType::Continuous | EntryType::GNUSparse => guard.file(&name, &mut entry)?,
            EntryType::Directory => guard.dir(&name)?,
            EntryType::Symlink | EntryType::Link => return Err(unsafe_entry(format!("{name} is a link"))),
            _ => {}
        }
    }
    Ok(())
}
