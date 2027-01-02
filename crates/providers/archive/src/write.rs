//! The built-in zip writer: stored, ZipCrypto for passwords, split into volumes when asked. `compress`; `outputs`:
//! result files; `remove_outputs`: a failed compress leaves nothing.

mod volumes;
mod zip;

use std::fs;
use std::path::Path;

use async_trait::async_trait;
use rmlx_types::{ArchiveFormat, CompressJob, Compressor, FileSet, StepId, TaskCtx, TaskError};

use crate::meter::blocking;
use crate::{BuiltIn, failed};

#[async_trait]
impl Compressor for BuiltIn {
    fn formats(&self) -> &[ArchiveFormat] {
        &[ArchiveFormat::Zip]
    }

    async fn compress(&self, job: CompressJob, ctx: &TaskCtx) -> Result<FileSet, TaskError> {
        if job.format != ArchiveFormat::Zip {
            return Err(failed(format!("{:?} isn't written here", job.format)));
        }
        blocking(ctx, move |meter| {
            let password = job.password.as_ref().map(|p| p.expose());
            let made = zip::write(meter, &job.source, &job.output, password).and_then(|()| match job.volume_size {
                Some(size) => volumes::split(meter, &job.output, size),
                None => Ok(vec![job.output.clone()]),
            });
            match made {
                Ok(paths) => Ok(outputs(meter.folder(), paths)),
                Err(e) => {
                    remove_outputs(meter.folder(), &job.output);
                    Err(e)
                }
            }
        })
        .await
    }
}

pub(crate) fn outputs(folder: &Path, paths: Vec<std::path::PathBuf>) -> FileSet {
    let entry = |path: std::path::PathBuf| {
        let size = folder.join(&path).metadata().map_or(0, |m| m.len());
        crate::entry(path, size, StepId::Compress)
    };
    FileSet::from(paths.into_iter().map(entry).collect::<Vec<_>>())
}

pub(crate) fn remove_outputs(folder: &Path, output: &Path) {
    let full = folder.join(output);
    _ = fs::remove_file(&full);
    let (Some(dir), Some(name)) = (full.parent(), full.file_name()) else { return };
    let prefix = format!("{}.", name.to_string_lossy());
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.strip_prefix(&prefix).is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())) {
            _ = fs::remove_file(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use rmlx_types::{ArchiveFormat, CompressJob, FileSet};

    use crate::BuiltIn;

    rmlx_testkit::compressor_contract!(|_| BuiltIn, |env| CompressJob {
        files: FileSet::from(vec![env.file("a.bin", 32 << 20).unwrap()]),
        source: "a.bin".into(),
        output: "a.bin.zip".into(),
        format: ArchiveFormat::Zip,
        password: None,
        volume_size: None,
    });
}
