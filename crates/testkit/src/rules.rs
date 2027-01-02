//! Rules shared by the contract suites. `monotonic`, `stops_on_cancel`, `nothing_left_running`, `no_panic`,
//! `fails_cleanly`: behaviour checks; `break_folder`, `stays_in_folder`: disk checks; `ends_complete`: final progress
//! matches files.

use std::future::{Future, poll_fn};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Component, Path, PathBuf};
use std::pin::pin;
use std::task::Poll;
use std::time::{Duration, Instant};
use std::{fs, io};

use rmlx_types::{FileSet, TaskCtx, TaskError};

use crate::env::Env;

pub(crate) async fn monotonic<T>(ctx: &TaskCtx, call: impl Future<Output = T>) -> Result<T, String> {
    let mut call = pin!(call);
    let (mut last, mut backwards) = (0, None);
    let out = poll_fn(|cx| {
        let poll = call.as_mut().poll(cx);
        let done = ctx.progress.snapshot().done;
        if done < last {
            backwards.get_or_insert((last, done));
        }
        last = done;
        poll
    })
    .await;
    match backwards {
        Some((from, to)) => Err(format!("progress went backwards from {from} to {to}")),
        None => Ok(out),
    }
}

pub(crate) async fn stops_on_cancel<T>(
    ctx: &TaskCtx,
    call: impl Future<Output = Result<T, TaskError>>,
) -> crate::Check {
    const LIMIT: Duration = Duration::from_secs(2);
    let mut call = pin!(call);
    if let Poll::Ready(out) = poll_fn(|cx| Poll::Ready(call.as_mut().poll(cx))).await {
        return Err(match out {
            Ok(_) => "finished before it could be cancelled; use a longer source".into(),
            Err(e) => format!("failed before it was cancelled: {e}"),
        });
    }
    ctx.cancel.cancel();
    let start = Instant::now();
    let out = tokio::time::timeout(LIMIT, call).await;
    if start.elapsed() > LIMIT {
        return Err("still running 2 s after cancel".into());
    }
    match out {
        Err(_) => Err("still running 2 s after cancel".into()),
        Ok(Err(TaskError::Cancelled)) => nothing_left_running(ctx).await,
        Ok(Ok(_)) => Err("cancel ended in success, not Cancelled".into()),
        Ok(Err(e)) => Err(format!("cancel ended in {e}, not Cancelled")),
    }
}

async fn nothing_left_running(ctx: &TaskCtx) -> crate::Check {
    let done = ctx.progress.snapshot().done;
    tokio::time::sleep(Duration::from_millis(100)).await;
    if ctx.progress.snapshot().done != done {
        return Err("still working after cancel returned".into());
    }
    Ok(())
}

pub(crate) async fn no_panic<T>(call: impl Future<Output = T>) -> Result<T, String> {
    let mut call = pin!(call);
    poll_fn(|cx| match catch_unwind(AssertUnwindSafe(|| call.as_mut().poll(cx))) {
        Ok(poll) => poll.map(Ok),
        Err(_) => Poll::Ready(Err("panicked instead of returning an error".into())),
    })
    .await
}

pub(crate) async fn fails_cleanly<T>(what: &str, call: impl Future<Output = Result<T, TaskError>>) -> crate::Check {
    match no_panic(call).await? {
        Err(TaskError::Failed { .. }) => Ok(()),
        Err(TaskError::Cancelled) => Err(format!("{what} ended as Cancelled, not Failed")),
        Ok(_) => Err(format!("{what} succeeded")),
    }
}

pub(crate) fn break_folder(env: &Env) -> crate::Check {
    let folder = env.folder();
    fs::remove_dir_all(&folder).and_then(|()| fs::write(&folder, "")).map_err(|e| e.to_string())
}

pub(crate) fn stays_in_folder<'a>(env: &Env, paths: impl IntoIterator<Item = &'a Path>) -> crate::Check {
    let folder = env.folder();
    let outside = beside(env).map_err(|e| e.to_string())?;
    if !outside.is_empty() {
        return Err(format!("wrote outside its task folder: {outside:?}"));
    }
    let real = fs::canonicalize(&folder).map_err(|e| e.to_string())?;
    for path in paths {
        let relative = path.strip_prefix(&folder).unwrap_or(path);
        let full = folder.join(relative);
        if !relative.components().all(|c| matches!(c, Component::Normal(_)))
            || !fs::symlink_metadata(&full).is_ok_and(|m| m.file_type().is_file())
            || !fs::canonicalize(&full).is_ok_and(|p| p.starts_with(&real))
        {
            return Err(format!("returned {} which is not a file inside its task folder", path.display()));
        }
    }
    Ok(())
}

fn beside(env: &Env) -> io::Result<Vec<PathBuf>> {
    let folder = env.folder();
    let mut found = Vec::new();
    for (dir, inner) in folder.ancestors().skip(1).zip(folder.ancestors()) {
        for entry in fs::read_dir(dir)? {
            let path = entry?.path();
            if path != inner {
                found.push(path);
            }
        }
        if dir == env.root() {
            break;
        }
    }
    Ok(found)
}

pub(crate) fn ends_complete(ctx: &TaskCtx, files: &FileSet) -> crate::Check {
    let end = ctx.progress.snapshot();
    if ctx.progress.overcounted() {
        return Err(format!("progress counted past its total of {}", end.total));
    }
    if end.total == 0 || end.done != end.total {
        return Err(format!("progress ended at {} of {}", end.done, end.total));
    }
    let size: u64 = files.files.iter().map(|f| f.size).sum();
    if size != end.total {
        return Err(format!("progress counted {} bytes for {size} bytes of files", end.total));
    }
    Ok(())
}
