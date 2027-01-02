//! Screenshots of each video (`-ss`). `take`: a few shots at once, of two videos at most, each video under one time
//! limit; `beside`: saves them next to the video; `times`: spreads the timestamps; `Screenshots`: the pipeline step;
//! `into_folder`: moves a single video into its own folder with its shots.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use async_trait::async_trait;
use futures_util::StreamExt as _;
use futures_util::stream;
use rmlx_types::{FileEntry, FileKind, FileSet, Prober, Step, StepId, TaskCtx, TaskError, TaskView, Thumbnailer};
use tokio::sync::Semaphore;

use super::{LIMIT, Thumbs, arg};
use crate::ffmpeg::Job;

const DEFAULT_COUNT: u32 = 10;
const AT_ONCE: usize = 4;

static VIDEOS: Semaphore = Semaphore::const_new(2);

pub(super) async fn take(
    thumbs: &Thumbs,
    file: &Path,
    count: u32,
    dir: &Path,
    name: impl Fn(u32) -> String,
    ctx: &TaskCtx,
) -> Result<Vec<PathBuf>, TaskError> {
    let Some(duration) = thumbs.prober.probe(file).await.ok().and_then(|info| info.duration) else {
        tracing::warn!(file = %file.display(), "no duration, so no screenshots");
        return Ok(Vec::new());
    };
    tokio::fs::create_dir_all(dir).await.map_err(|e| super::failed(&e))?;
    let (input, folder) = (arg(file)?, std::path::absolute(&ctx.folder).map_err(|e| super::failed(&e))?);
    let outs: Vec<PathBuf> = (0..count).map(|i| dir.join(name(i))).collect();
    let mut runs = Vec::new();
    for (at, out) in times(duration.as_secs(), count).into_iter().zip(&outs) {
        let args = [OsString::from("-ss"), at.to_string().into(), "-i".into(), input.clone()]
            .into_iter()
            .chain(["-q:v", "1", "-frames:v", "1"].map(OsString::from))
            .chain([arg(out)?])
            .collect();
        runs.push(thumbs.ffmpeg.run(Job { args, dir: folder.clone(), ..Job::default() }, ctx));
    }
    let _turn = VIDEOS.acquire().await.map_err(|e| super::failed(&e))?;
    let shots = stream::iter(runs).buffered(AT_ONCE).collect::<Vec<_>>();
    let first = match tokio::time::timeout(LIMIT, shots).await {
        Ok(results) => results.into_iter().next().unwrap_or(Ok(())),
        Err(_) => Err(TaskError::failed("media.ffmpeg_failed", "screenshots ran past 60 s")),
    };
    if let Err(e) = first {
        _ = tokio::fs::remove_dir_all(dir).await;
        return Err(e);
    }
    Ok(outs.into_iter().filter(|out| out.is_file()).collect())
}

pub(super) async fn beside(thumbs: &Thumbs, file: &Path, count: u32, ctx: &TaskCtx) -> Result<Vec<PathBuf>, TaskError> {
    let stem = stem(file);
    let dir = file.with_file_name(format!("{stem}_mltbss"));
    take(thumbs, file, count, &dir, |i| format!("SS.{stem}_{i:02}.png"), ctx).await
}

fn times(duration: u64, count: u32) -> Vec<u64> {
    let interval = duration / (u64::from(count) + 1);
    (1..=u64::from(count)).map(|k| k * interval).collect()
}

fn stem(path: &Path) -> String {
    path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

pub(super) struct Screenshots {
    pub(super) prober: Arc<dyn Prober>,
    pub(super) thumbnailer: Arc<dyn Thumbnailer>,
}

#[async_trait]
impl Step for Screenshots {
    fn id(&self) -> StepId {
        StepId::Screenshots
    }

    fn provider(&self) -> &str {
        "media"
    }

    fn wanted(&self, task: TaskView<'_>) -> bool {
        task.spec.opts.screenshots.is_some()
    }

    async fn run(&self, task: TaskView<'_>, ctx: &TaskCtx, mut files: FileSet) -> Result<FileSet, TaskError> {
        let count = task.spec.opts.screenshots.and_then(|s| s.count).unwrap_or(DEFAULT_COUNT);
        let mut videos = Vec::new();
        for (i, entry) in files.files.iter().enumerate() {
            if entry.part.is_some() {
                continue;
            }
            let path = ctx.folder.join(&entry.path);
            if ctx
                .cancel
                .run_until_cancelled(self.prober.probe(&path))
                .await
                .ok_or(TaskError::Cancelled)?
                .is_ok_and(|m| m.is_video())
            {
                videos.push(i);
            }
        }
        let total = u32::try_from(videos.len()).unwrap_or(u32::MAX);
        let mut shots = Vec::new();
        for (done, i) in videos.iter().enumerate() {
            let video = &files.files[*i];
            ctx.progress.update_detail(|d| {
                d.sub_name = video.path.to_string_lossy().into_owned();
                d.count = (u32::try_from(done).unwrap_or(u32::MAX), total);
            });
            match self.thumbnailer.screenshots(&video.path, count, ctx).await {
                Ok(made) => shots.extend(made),
                Err(TaskError::Cancelled) => return Err(TaskError::Cancelled),
                Err(e) => tracing::warn!(%e, video = %video.path.display(), "screenshots failed"),
            }
        }
        ctx.progress.update_detail(|d| d.count = (total, total));
        if files.is_single_file() && !shots.is_empty() {
            let video = files.files[0].path.clone();
            let folder = into_folder(ctx, &video).await.map_err(|e| super::failed(&e))?;
            let moved =
                |path: &Path| folder.join(path.strip_prefix(video.parent().unwrap_or(Path::new(""))).unwrap_or(path));
            files.files[0].path = moved(&video);
            shots = shots.iter().map(|shot| moved(shot)).collect();
        }
        for shot in shots {
            let size = tokio::fs::metadata(ctx.folder.join(&shot)).await.map_or(0, |m| m.len());
            files.files.push(FileEntry {
                origin_step: Some(StepId::Screenshots),
                ..FileEntry::new(shot, size, FileKind::Image)
            });
        }
        Ok(files)
    }
}

async fn into_folder(ctx: &TaskCtx, video: &Path) -> std::io::Result<PathBuf> {
    let stem = stem(video);
    let mut folder = video.with_file_name(rmlx_tools::files::folder(&stem));
    if tokio::fs::metadata(ctx.folder.join(&folder)).await.is_ok_and(|m| m.is_file()) {
        folder = video.with_file_name(format!("{stem}_temp"));
    }
    tokio::fs::create_dir_all(ctx.folder.join(&folder)).await?;
    let shots = video.with_file_name(format!("{stem}_mltbss"));
    for path in [video.to_path_buf(), shots] {
        let name = path.file_name().unwrap_or_default();
        tokio::fs::rename(ctx.folder.join(&path), ctx.folder.join(&folder).join(name)).await?;
    }
    Ok(folder)
}

#[cfg(test)]
mod tests {
    use super::times;

    #[test]
    fn shots_are_spread_as_wzmlx_spreads_them() {
        assert_eq!(times(125, 4), [25, 50, 75, 100]);
        assert_eq!(times(20, 10), [1, 2, 3, 4, 5, 6, 7, 8, 9, 10]);
        assert_eq!(times(5, 10), [0; 10]);
    }
}
