//! Scripted work shared by fakes. `Flaw`: defects the suites must catch; `write_file`, `write_bytes`: chunked writes;
//! `cancelled`, `accept`, `fail`: flaw-aware results.

use std::io::Write;
use std::sync::Arc;
use std::time::Duration;

use rmlx_types::{Accept, FileEntry, FileKind, TaskCtx, TaskError};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Flaw {
    #[default]
    None,
    ProgressBackwards,
    IgnoresCancel,
    WritesOutside,
    OverLimit,
    SwallowsErrors,
    BadSpec,
    ForeignButton,
    ForeignPress,
    Incomplete,
    RefusesInput,
    RepeatsAlias,
    PanicsOnError,
    LeavesWorker,
    ConnectsEarly,
    IgnoresPause,
    NoControl,
    NoStats,
    IgnoresSelect,
}

const CHUNK: u64 = 1024;
const CHUNKS: u64 = 4;

pub(crate) async fn write_file(ctx: &TaskCtx, name: &str, flaw: Flaw) -> Result<FileEntry, TaskError> {
    write_bytes(ctx, name, flaw, &[0; (CHUNK * CHUNKS) as usize]).await
}

pub(crate) async fn write_bytes(ctx: &TaskCtx, name: &str, flaw: Flaw, bytes: &[u8]) -> Result<FileEntry, TaskError> {
    let path = if flaw == Flaw::WritesOutside { format!("../{name}") } else { name.to_owned() };
    let mut file = std::fs::File::create(ctx.folder.join(&path)).map_err(|e| fail(flaw, io_failed(e)))?;
    let size = bytes.len() as u64;
    ctx.progress.set_total(size + CHUNK * u64::from(flaw == Flaw::Incomplete));
    for (chunk, part) in (1..).zip(bytes.chunks(bytes.len().div_ceil(CHUNKS as usize).max(1))) {
        if ctx.cancel.is_cancelled() && flaw != Flaw::IgnoresCancel {
            return Err(cancelled(ctx, flaw));
        }
        file.write_all(part).map_err(io_failed)?;
        ctx.progress.advance(part.len() as u64);
        if flaw == Flaw::ProgressBackwards && chunk == 3 {
            ctx.progress.set_total(CHUNK);
        }
        if flaw == Flaw::IgnoresCancel {
            tokio::time::sleep(Duration::from_secs(1)).await;
        } else {
            tokio::task::yield_now().await;
        }
    }
    Ok(FileEntry::new(path, size, FileKind::Other))
}

pub(crate) fn cancelled(ctx: &TaskCtx, flaw: Flaw) -> TaskError {
    if flaw == Flaw::LeavesWorker {
        let progress = Arc::clone(&ctx.progress);
        tokio::spawn(async move {
            for _ in 0..100 {
                progress.advance(1);
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        });
    }
    TaskError::Cancelled
}

pub(crate) fn accept(flaw: Flaw) -> Accept {
    if flaw == Flaw::RefusesInput { Accept::No } else { Accept::Yes(1) }
}

#[expect(clippy::panic, reason = "the broken fake the suites must catch")]
pub(crate) fn fail(flaw: Flaw, error: TaskError) -> TaskError {
    if flaw == Flaw::PanicsOnError {
        panic!("{error}");
    }
    error
}

fn io_failed(error: std::io::Error) -> TaskError {
    TaskError::failed("task.io", error.to_string())
}
