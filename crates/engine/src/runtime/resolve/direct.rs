//! Several direct files downloaded in turn into their folders under the task folder; a failed file is skipped, and the
//! task fails only if all do. `folder`, `name`, `plain`: refuse paths leaving the task folder; `download`: runs the
//! files with summed progress; `following`: one file's download.

use std::path::{Path, PathBuf};
use std::pin::pin;
use std::sync::Arc;
use std::time::Duration;

use futures_util::future::{Either, select};
use rmlx_tools::files;
use rmlx_types::{DirectFile, DownloadJob, Downloaded, Downloader, FileSet, Progress, Source, TaskCtx, TaskError};
use tracing::warn;

const TICK: Duration = Duration::from_millis(500);

pub(crate) fn folder(path: Option<&str>) -> Result<PathBuf, TaskError> {
    let Some(path) = path else { return Ok(PathBuf::new()) };
    path.split(['/', '\\']).filter(|p| !p.is_empty()).map(|part| plain(part, path)).collect()
}

pub(crate) fn name(name: Option<String>) -> Result<Option<String>, TaskError> {
    match name {
        Some(n) if n.contains(['/', '\\']) => Err(refused(&n)),
        Some(n) => plain(&n, &n).map(Some),
        None => Ok(None),
    }
}

fn plain(part: &str, whole: &str) -> Result<String, TaskError> {
    let drive = matches!(part.as_bytes(), [letter, b':'] if letter.is_ascii_alphabetic());
    if drive || matches!(part, "." | "..") { Err(refused(whole)) } else { Ok(files::name(part)) }
}

fn refused(path: &str) -> TaskError {
    TaskError::with_args("pipeline.bad_path", &[("path", path)], "a resolver's path leaves the task folder")
}

pub(crate) async fn download(
    downloader: &dyn Downloader,
    job: &DownloadJob,
    files: &[DirectFile],
    ctx: &TaskCtx,
) -> Result<Downloaded, TaskError> {
    let mut checked = files
        .iter()
        .map(|f| Ok((folder(f.path.as_deref())?, name(f.name.clone())?)))
        .collect::<Result<Vec<_>, TaskError>>()?;
    if files.iter().all(|f| f.size.is_some()) {
        ctx.progress.set_total(files.iter().filter_map(|f| f.size).sum());
    }
    let mut top = checked.first().and_then(|(folder, name)| first(folder).or_else(|| name.clone()));
    let shared = checked.first().and_then(|(folder, _)| first(folder));
    if checked.len() > 1 && (shared.is_none() || checked.iter().any(|(folder, _)| first(folder) != shared)) {
        let title = Some(ctx.progress.snapshot().detail.name).filter(|title| !title.is_empty());
        let named = files::name(&job.opts.name.clone().or(title).or(top).unwrap_or_default());
        for (folder, _) in &mut checked {
            *folder = Path::new(&named).join(&folder);
        }
        top = Some(named);
    }
    if let Some(top) = top.filter(|_| job.opts.name.is_none()) {
        ctx.progress.update_detail(|d| d.name = top);
    }
    let count = u32::try_from(files.len()).unwrap_or(u32::MAX);
    let mut set = FileSet::default();
    let mut base = 0;
    for ((file, (folder, name)), done) in files.iter().zip(checked).zip(0..) {
        if ctx.cancel.is_cancelled() {
            return Err(TaskError::Cancelled);
        }
        ctx.progress.update_detail(|d| d.count = (done, count));
        let sub = TaskCtx { folder: ctx.folder.join(&folder), progress: Arc::new(Progress::default()), ..ctx.clone() };
        tokio::fs::create_dir_all(&sub.folder)
            .await
            .map_err(|e| TaskError::failed("pipeline.bad_path", e.to_string()))?;
        let mut one = job.clone();
        one.source = Source::Url(file.url.clone());
        one.opts.headers.extend(file.headers.iter().cloned());
        one.opts.name = name;
        let got = match following(downloader.download(&one, &sub), &sub.progress, &ctx.progress, base).await {
            Ok(got) => got,
            Err(TaskError::Cancelled) => return Err(TaskError::Cancelled),
            Err(error) => {
                warn!(%error, "a file of the folder failed");
                continue;
            }
        };
        for mut entry in got.files.files {
            entry.path = folder.join(&entry.path);
            base += entry.size;
            set.files.push(entry);
        }
        ctx.progress.set_done(base);
    }
    ctx.progress.update_detail(|d| d.count = (count, count));
    if set.files.is_empty() {
        return Err(TaskError::failed("pipeline.all_failed", "every file failed"));
    }
    Ok(set.into())
}

fn first(folder: &Path) -> Option<String> {
    folder.components().next().map(|c| c.as_os_str().to_string_lossy().into_owned())
}

async fn following(
    work: impl Future<Output = Result<Downloaded, TaskError>>,
    one: &Progress,
    task: &Progress,
    base: u64,
) -> Result<Downloaded, TaskError> {
    let mut work = pin!(work);
    loop {
        match select(work.as_mut(), pin!(tokio::time::sleep(TICK))).await {
            Either::Left((done, _)) => return done,
            Either::Right(((), _)) => {
                let now = one.snapshot();
                task.set_done(base + now.done);
                task.set_speed(now.speed);
            }
        }
    }
}
