//! The built-in reader for zip, 7z, tar, single compressed files and split volumes; first choice, with the 7z tool as
//! fallback. `format`: detects by name; `extract`, `unpack`: run it; `archive_size`: size including volumes.

mod guard;
mod sevenz;
mod tar;
mod volumes;
mod zip;

use std::io::{self, Read};
use std::path::Path;

use async_trait::async_trait;
use rmlx_types::{Accept, ExtractJob, Extractor, FileEntry, FileSet, TaskCtx, TaskError};

use guard::Guard;
pub(crate) use guard::safe;
pub(crate) use volumes::volumes;

use crate::meter::{Meter, blocking};
use crate::{BuiltIn, failed};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Format {
    Zip,
    SevenZ,
    Tar(Codec),
    Single(Codec),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Codec {
    Plain,
    Gz,
    Bz2,
    Xz,
    Zst,
}

impl Codec {
    fn reader<'a>(self, input: impl Read + 'a) -> io::Result<Box<dyn Read + 'a>> {
        Ok(match self {
            Self::Plain => Box::new(input),
            Self::Gz => Box::new(flate2::read::MultiGzDecoder::new(input)),
            Self::Bz2 => Box::new(bzip2::read::MultiBzDecoder::new(input)),
            Self::Xz => Box::new(lzma_rust2::XzReader::new(input, true)),
            Self::Zst => Box::new(zstd::stream::read::Decoder::new(input)?),
        })
    }
}

fn format(name: &str) -> Option<Format> {
    let name = name.trim().to_lowercase();
    let ends = |exts: &[&str]| exts.iter().any(|ext| name.ends_with(ext));
    let first_volume = |ext: &str| {
        name.rsplit_once('.').is_some_and(|(stem, n)| {
            stem.ends_with(ext)
                && !n.is_empty()
                && n.bytes().all(|b| b.is_ascii_digit())
                && n.trim_start_matches('0') == "1"
        })
    };
    Some(match () {
        () if ends(&[".tar.gz", ".tgz"]) => Format::Tar(Codec::Gz),
        () if ends(&[".tar.bz2", ".tbz2", ".tbz"]) => Format::Tar(Codec::Bz2),
        () if ends(&[".tar.xz", ".txz"]) => Format::Tar(Codec::Xz),
        () if ends(&[".tar.zst", ".tzst"]) => Format::Tar(Codec::Zst),
        () if ends(&[".tar"]) => Format::Tar(Codec::Plain),
        () if ends(&[".zip", ".cbz"]) || first_volume(".zip") => Format::Zip,
        () if ends(&[".7z"]) || first_volume(".7z") => Format::SevenZ,
        () if ends(&[".gz"]) => Format::Single(Codec::Gz),
        () if ends(&[".bz2"]) => Format::Single(Codec::Bz2),
        () if ends(&[".xz"]) => Format::Single(Codec::Xz),
        () if ends(&[".zst"]) => Format::Single(Codec::Zst),
        () => return None,
    })
}

#[async_trait]
impl Extractor for BuiltIn {
    fn handles(&self, file: &FileEntry) -> Accept {
        let name = file.path.file_name().map(|n| n.to_string_lossy()).unwrap_or_default();
        format(&name).map_or(Accept::No, |_| Accept::Yes(2))
    }

    async fn extract(&self, job: &ExtractJob, ctx: &TaskCtx) -> Result<FileSet, TaskError> {
        let name = job.archive.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let format = format(&name).ok_or_else(|| failed(format!("{name} isn't a built-in format")))?;
        let (archive, into, limit) = (job.archive.path.clone(), job.into.clone(), job.limit);
        let password = job.password.as_ref().map(|p| p.expose().to_owned());
        blocking(ctx, move |meter| {
            let mut guard = Guard::new(meter, into, limit);
            match unpack(format, &archive, password.as_deref(), meter, &mut guard) {
                Ok(()) => Ok(FileSet::from(guard.finish())),
                Err(e) => {
                    guard.abort();
                    Err(e)
                }
            }
        })
        .await
    }
}

fn unpack(
    format: Format,
    archive: &Path,
    password: Option<&str>,
    meter: &Meter,
    guard: &mut Guard<'_>,
) -> Result<(), TaskError> {
    let parts = volumes(meter.folder(), archive);
    let input = volumes::Joined::open(meter.folder(), &parts).map_err(failed)?;
    let input = meter.counted(io::BufReader::with_capacity(1 << 16, input));
    match format {
        Format::Zip => zip::extract(input, password, guard),
        Format::SevenZ => sevenz::extract(input, password, guard),
        Format::Tar(codec) => tar::extract(codec.reader(input).map_err(failed)?, guard),
        Format::Single(codec) => {
            let stem = archive.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            guard.file(&stem, &mut codec.reader(input).map_err(failed)?)
        }
    }
}

pub(crate) fn archive_size(folder: &Path, archive: &Path) -> u64 {
    volumes(folder, archive).iter().filter_map(|p| folder.join(p).metadata().ok()).map(|m| m.len()).sum()
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod truncated;
