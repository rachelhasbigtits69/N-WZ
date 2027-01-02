//! Every ffmpeg step except screenshots. `steps`: `-ff`, metadata, convert, sample video, split; `Kit`: shared probe
//! and run that logs a failed file and goes on; `Media`: the `Transcoder` running ffmpeg on one file; `folder_for`,
//! `move_into`, `made`: place outputs; `arg`: absolute paths.

mod convert;
mod custom;
mod metadata;
mod sample;
mod split;

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use async_trait::async_trait;
use rmlx_tools::Host;
use rmlx_types::{
    FileEntry, FileKind, FileSet, MediaInfo, MediaJob, Prober, Provider, Step, StepId, TaskCtx, TaskError, Transcoder,
};

use crate::ffmpeg::{Ffmpeg, Job, Meter};

pub(crate) fn transcoder(host: &Host, prober: Arc<dyn Prober>) -> Arc<dyn Transcoder> {
    Arc::new(Media { ffmpeg: Ffmpeg::new(host), prober })
}

pub(crate) fn steps(prober: &Arc<dyn Prober>, transcoder: &Arc<dyn Transcoder>) -> Vec<Arc<dyn Step>> {
    let kit = || Kit { prober: Arc::clone(prober), transcoder: Arc::clone(transcoder) };
    vec![
        Arc::new(custom::Custom(kit())),
        Arc::new(metadata::Metadata(kit())),
        Arc::new(convert::Convert(kit())),
        Arc::new(sample::Sample(kit())),
        Arc::new(split::Split(kit())),
    ]
}

pub(super) struct Kit {
    prober: Arc<dyn Prober>,
    transcoder: Arc<dyn Transcoder>,
}

impl Kit {
    async fn probe(&self, ctx: &TaskCtx, path: &Path) -> Result<MediaInfo, TaskError> {
        let probe = ctx.cancel.run_until_cancelled(self.prober.probe(&ctx.folder.join(path))).await;
        Ok(probe.ok_or(TaskError::Cancelled)?.unwrap_or_default())
    }

    async fn run(
        &self,
        job: &MediaJob,
        entry: &FileEntry,
        before: u64,
        ctx: &TaskCtx,
    ) -> Result<Option<FileSet>, TaskError> {
        ctx.progress.set_done(before);
        ctx.progress.update_detail(|d| d.sub_name = name(&entry.path));
        match self.transcoder.run(job, entry, ctx).await {
            Ok(made) => Ok(Some(made)),
            Err(TaskError::Cancelled) => Err(TaskError::Cancelled),
            Err(e) => {
                tracing::warn!(%e, file = %entry.path.display(), "ffmpeg step failed; the file is kept");
                Ok(None)
            }
        }
    }
}

struct Media {
    ffmpeg: Ffmpeg,
    prober: Arc<dyn Prober>,
}

impl Provider for Media {
    fn id(&self) -> &str {
        "media"
    }

    fn requires(&self) -> &[&str] {
        &["ffmpeg", "ffprobe"]
    }
}

#[async_trait]
impl Transcoder for Media {
    async fn run(&self, job: &MediaJob, file: &FileEntry, ctx: &TaskCtx) -> Result<FileSet, TaskError> {
        let work = async {
            let files = match job {
                MediaJob::Convert { kind, ext } => convert::run(self, file, *kind, ext, ctx).await?,
                MediaJob::Sample { seconds, part } => sample::run(self, file, *seconds, *part, ctx).await?,
                MediaJob::VideoSplit { part_size, max_size } => {
                    split::video::run(self, file, *part_size, *max_size, ctx).await?
                }
                MediaJob::Metadata { video, audio, subtitle, global } => {
                    let templates = [video, audio, subtitle, global].map(|t| t.as_deref());
                    metadata::run(self, file, templates, ctx).await?
                }
                MediaJob::Custom { argv, delete_input } => custom::run(self, file, argv, *delete_input, ctx).await?,
            };
            Ok(FileSet::from(files))
        };
        ctx.cancel.run_until_cancelled(work).await.unwrap_or(Err(TaskError::Cancelled))
    }
}

impl Media {
    async fn ffmpeg(&self, args: Vec<OsString>, meter: Meter, ctx: &TaskCtx) -> Result<(), TaskError> {
        let dir = std::path::absolute(&ctx.folder).map_err(|e| failed(&e))?;
        let before = ctx.progress.snapshot().done;
        self.ffmpeg.run(Job { args, dir, timeout: None, meter: Some((meter, before)) }, ctx).await
    }

    async fn meter(&self, ctx: &TaskCtx, path: &Path) -> Meter {
        let duration = self.prober.probe(&ctx.folder.join(path)).await.ok().and_then(|info| info.duration);
        Meter { duration, size: tokio::fs::metadata(ctx.folder.join(path)).await.ok().map(|m| m.len()) }
    }

    async fn made(&self, ctx: &TaskCtx, path: PathBuf, step: StepId, kind: FileKind) -> FileEntry {
        let size = tokio::fs::metadata(ctx.folder.join(&path)).await.map_or(0, |m| m.len());
        FileEntry { origin_step: Some(step), ..FileEntry::new(path, size, kind) }
    }
}

fn kind(info: &MediaInfo) -> FileKind {
    if info.is_video() {
        FileKind::Video
    } else if info.is_audio() {
        FileKind::Audio
    } else if info.image {
        FileKind::Image
    } else {
        FileKind::Other
    }
}

fn arg(ctx: &TaskCtx, path: &Path) -> Result<OsString, TaskError> {
    std::path::absolute(ctx.folder.join(path)).map(PathBuf::into_os_string).map_err(|e| failed(&e))
}

fn split_name(path: &Path) -> (String, String) {
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let ext = path.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    (stem, ext)
}

fn name(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

async fn folder_for(ctx: &TaskCtx, file: &Path) -> Result<PathBuf, TaskError> {
    let (stem, _) = split_name(file);
    let mut folder = file.with_file_name(rmlx_tools::files::folder(&stem));
    if tokio::fs::metadata(ctx.folder.join(&folder)).await.is_ok_and(|m| m.is_file()) {
        folder = file.with_file_name(format!("{stem}_temp"));
    }
    tokio::fs::create_dir_all(ctx.folder.join(&folder)).await.map_err(|e| io_failed(&e))?;
    Ok(folder)
}

async fn move_into(ctx: &TaskCtx, path: &Path, folder: &Path) -> Result<PathBuf, TaskError> {
    let to = folder.join(path.file_name().unwrap_or_default());
    tokio::fs::rename(ctx.folder.join(path), ctx.folder.join(&to)).await.map_err(|e| io_failed(&e))?;
    Ok(to)
}

fn failed(e: &dyn std::fmt::Display) -> TaskError {
    TaskError::failed("media.ffmpeg_failed", e.to_string())
}

fn io_failed(e: &dyn std::fmt::Display) -> TaskError {
    TaskError::failed("media.files_failed", e.to_string())
}
