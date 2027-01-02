//! The `-z` step: packs the task's item, split into volumes when leeching over the split size; the source goes only on
//! success. `Compress`: the step; `packers`: compressor plugins in their first format, then the built-in ones as zip;
//! `extension`: a format's file ending; `volume_size`: split size, equal splits optional.

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

use async_trait::async_trait;
use rmlx_types::{
    ArchiveFormat, CompressJob, Compressor, FileEntry, FileSet, Step, StepId, TaskCtx, TaskError, TaskView,
};

use super::{file_name, rescan, root};
use crate::write::remove_outputs;
use crate::{failed, size_of};

pub(crate) struct Compress {
    pub(crate) compressors: Vec<Arc<dyn Compressor>>,
}

pub(crate) fn volume_size(size: u64, split: u64, equal: bool) -> u64 {
    if !equal || split == 0 {
        return split;
    }
    let parts = size.div_ceil(split);
    size / parts + size % parts
}

const fn extension(format: ArchiveFormat) -> &'static str {
    match format {
        ArchiveFormat::Zip => "zip",
        ArchiveFormat::SevenZ => "7z",
        ArchiveFormat::Tar => "tar",
        ArchiveFormat::TarGz => "tar.gz",
        ArchiveFormat::TarXz => "tar.xz",
        ArchiveFormat::TarZst => "tar.zst",
    }
}

impl Compress {
    fn packers(&self) -> impl Iterator<Item = (&Arc<dyn Compressor>, ArchiveFormat)> {
        let plugins = self.compressors.iter().filter(|c| c.plugin());
        let built_in = self.compressors.iter().filter(|c| !c.plugin() && c.formats().contains(&ArchiveFormat::Zip));
        plugins
            .filter_map(|c| c.formats().first().map(|format| (c, *format)))
            .chain(built_in.map(|c| (c, ArchiveFormat::Zip)))
    }
}

#[async_trait]
impl Step for Compress {
    fn id(&self) -> StepId {
        StepId::Compress
    }

    fn provider(&self) -> &str {
        "archive"
    }

    fn wanted(&self, task: TaskView<'_>) -> bool {
        task.spec.opts.compress.is_some()
    }

    async fn run(&self, task: TaskView<'_>, ctx: &TaskCtx, files: FileSet) -> Result<FileSet, TaskError> {
        let Some(root) = root(&files) else { return Ok(files) };
        let password = task.spec.opts.compress.as_ref().and_then(|a| a.password.clone());
        let size = size_of(&ctx.folder.join(&root));
        let (source, moved) = if ctx.leech.is_some() && files.is_single_file() {
            let stem = root.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            let mut dir = root.with_file_name(rmlx_tools::files::folder(&stem));
            if ctx.folder.join(&dir).is_file() {
                dir = root.with_file_name(format!("{stem}_temp"));
            }
            let source = dir.join(file_name(&root));
            fs::create_dir_all(ctx.folder.join(&dir)).map_err(failed)?;
            fs::rename(ctx.folder.join(&root), ctx.folder.join(&source)).map_err(failed)?;
            (source, Some(dir))
        } else {
            (root.clone(), None)
        };
        let volume =
            ctx.leech.filter(|l| size > l.split_size).map(|l| volume_size(size, l.part_size(size), l.equal_splits));
        let packed = files.files.iter().filter(|f| f.path.starts_with(&root)).map(|f| {
            let path = if moved.is_some() { source.clone() } else { f.path.clone() };
            FileEntry { path, ..f.clone() }
        });
        let packed = FileSet::from(packed.collect::<Vec<_>>());
        ctx.progress.set_total(size);
        let mut made = None;
        for (compressor, format) in self.packers() {
            let output = source.with_file_name(format!("{}.{}", file_name(&source), extension(format)));
            let job = CompressJob {
                files: packed.clone(),
                source: source.clone(),
                output: output.clone(),
                format,
                password: password.clone(),
                volume_size: volume,
            };
            match compressor.compress(job, ctx).await {
                Ok(files) if files.files.is_empty() || files.files.iter().any(|f| f.path.starts_with(&source)) => {
                    tracing::warn!(compressor = compressor.id(), "it made no archive");
                    remove_outputs(&ctx.folder, &output);
                }
                Ok(files) => {
                    made = Some(files);
                    break;
                }
                Err(TaskError::Cancelled) => return Err(TaskError::Cancelled),
                Err(e) => {
                    tracing::warn!(%e, compressor = compressor.id(), "unable to compress");
                    remove_outputs(&ctx.folder, &output);
                }
            }
        }
        let new: Vec<PathBuf> = match (made, moved) {
            (Some(made), moved) => {
                let full = ctx.folder.join(&source);
                _ = if full.is_dir() { fs::remove_dir_all(full) } else { fs::remove_file(full) };
                moved.map_or_else(|| made.files.into_iter().map(|f| f.path).collect(), |dir| vec![dir])
            }
            (None, moved) => vec![moved.unwrap_or_else(|| root.clone())],
        };
        Ok(rescan(&ctx.folder, files, &root, &new, StepId::Compress))
    }
}
