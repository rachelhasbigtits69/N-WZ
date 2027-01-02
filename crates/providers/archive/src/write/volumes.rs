//! `split`: cuts a written archive into plain `.001` volumes from the end, so disk use stays at most one volume over.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use rmlx_types::TaskError;

use crate::failed;
use crate::meter::Meter;

pub(super) fn split(meter: &Meter, output: &Path, size: u64) -> Result<Vec<PathBuf>, TaskError> {
    let folder = meter.folder();
    let file_name = output.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let name = |k: u64| output.with_file_name(format!("{file_name}.{k:03}"));
    let file = OpenOptions::new().read(true).write(true).open(folder.join(output)).map_err(failed)?;
    let parts = file.metadata().map_err(failed)?.len().div_ceil(size.max(1)).max(1);
    for k in (1..parts).rev() {
        let start = k * size;
        (&file).seek(SeekFrom::Start(start)).map_err(failed)?;
        let mut to = File::create_new(folder.join(name(k + 1))).map_err(failed)?;
        io::copy(&mut meter.checked(&file).take(size), &mut to).map_err(failed)?;
        file.set_len(start).map_err(failed)?;
    }
    drop(file);
    fs::rename(folder.join(output), folder.join(name(1))).map_err(failed)?;
    Ok((1..=parts).map(name).collect())
}
