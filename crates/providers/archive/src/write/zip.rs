//! `write`: zips the item under its own name, file or folder; `entry_name`: forward-slash paths.

use std::fs::{self, OpenOptions};
use std::io::{self, BufWriter, Write};
use std::path::{Component, Path};

use rmlx_tools::files;
use rmlx_types::TaskError;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use crate::meter::Meter;
use crate::{failed, unsafe_entry};
use rmlx_tools::files::is_link;

pub(super) fn write(meter: &Meter, source: &Path, output: &Path, password: Option<&str>) -> Result<(), TaskError> {
    let folder = meter.folder();
    let meta = fs::symlink_metadata(folder.join(source)).map_err(failed)?;
    if is_link(&meta) {
        return Err(unsafe_entry(format!("{} is a link", source.display())));
    }
    let items = if meta.is_dir() {
        let walked = files::walk(&folder.join(source)).map_err(failed)?;
        walked.into_iter().filter_map(|p| p.strip_prefix(folder).ok().map(Path::to_path_buf)).collect()
    } else {
        vec![source.to_path_buf()]
    };
    let out = OpenOptions::new().write(true).create_new(true).open(folder.join(output)).map_err(failed)?;
    let mut zip = ZipWriter::new(BufWriter::new(out));
    let mut options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    if let Some(password) = password {
        use zip::unstable::write::FileOptionsExt;
        options = options.with_deprecated_encryption(password.as_bytes()).map_err(failed)?;
    }
    let base = source.parent().unwrap_or(Path::new(""));
    for item in items {
        let name = entry_name(item.strip_prefix(base).unwrap_or(&item));
        let input = files::beneath(folder, &item).map_err(failed)?;
        let size = input.metadata().map_err(failed)?.len();
        zip.start_file(name, options.large_file(size >= u64::from(u32::MAX))).map_err(failed)?;
        io::copy(&mut meter.counted(input), &mut zip).map_err(failed)?;
    }
    zip.finish().map_err(failed)?.flush().map_err(failed)
}

fn entry_name(path: &Path) -> String {
    let parts = path.components().filter_map(|c| match c {
        Component::Normal(part) => Some(part.to_string_lossy()),
        _ => None,
    });
    parts.collect::<Vec<_>>().join("/")
}
