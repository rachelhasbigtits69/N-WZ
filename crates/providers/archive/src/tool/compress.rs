//! `7z a`: stored, multithreaded, optional volumes. `args`: the argument list, password prompted not passed;
//! `compress`: runs it; `volumes`: the written parts.

use std::ffi::OsString;
use std::fs;
use std::path::PathBuf;

use async_trait::async_trait;
use rmlx_types::{ArchiveFormat, CompressJob, Compressor, FileSet, TaskCtx, TaskError};

use super::{Call, SevenZ, arg, stdin};
use crate::write::{outputs, remove_outputs};
use crate::{failed, size_of};

pub(super) fn args(volume: Option<u64>, password: bool, output: OsString, source: OsString) -> Vec<OsString> {
    let mut args: Vec<OsString> = volume.map(|size| format!("-v{size}b").into()).into_iter().collect();
    args.extend(["a", "-mx=0", "-mmt=on"].map(OsString::from));
    if password {
        args.push("-p".into());
    }
    args.extend([output, source]);
    args.extend(["-bsp1", "-bse1", "-bb3"].map(OsString::from));
    args
}

#[async_trait]
impl Compressor for SevenZ {
    fn formats(&self) -> &[ArchiveFormat] {
        &[ArchiveFormat::Zip]
    }

    async fn compress(&self, job: CompressJob, ctx: &TaskCtx) -> Result<FileSet, TaskError> {
        if job.format != ArchiveFormat::Zip {
            return Err(failed(format!("{:?} isn't written here", job.format)));
        }
        let size = size_of(&ctx.folder.join(&job.source));
        let args = args(job.volume_size, job.password.is_some(), arg(ctx, &job.output)?, arg(ctx, &job.source)?);
        let call = Call { args, stdin: stdin(job.password.as_ref(), 2), progress: Some(size) };
        if let Err(e) = self.run(call, ctx).await {
            remove_outputs(&ctx.folder, &job.output);
            return Err(e);
        }
        let made = match job.volume_size {
            None => vec![job.output.clone()],
            Some(_) => volumes(ctx, &job.output),
        };
        Ok(outputs(&ctx.folder, made))
    }
}

fn volumes(ctx: &TaskCtx, output: &std::path::Path) -> Vec<PathBuf> {
    let name = output.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let mut found: Vec<(u64, PathBuf)> = fs::read_dir(ctx.folder.join(output).parent().unwrap_or(&ctx.folder))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let file = e.file_name().to_string_lossy().into_owned();
            let n = file.strip_prefix(&name)?.strip_prefix('.')?.parse().ok()?;
            Some((n, output.with_file_name(file)))
        })
        .collect();
    found.sort();
    found.into_iter().map(|(_, path)| path).collect()
}
