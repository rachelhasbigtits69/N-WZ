//! Archive work on the blocking pool with progress and cancellation. `blocking`: waits so nothing outlives it;
//! `Meter`, `Counted`: readers that count bytes and stop at the next read once cancelled.

use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;

use rmlx_types::{TaskCtx, TaskError};

pub(crate) async fn blocking<T: Send + 'static>(
    ctx: &TaskCtx,
    work: impl FnOnce(&Meter) -> Result<T, TaskError> + Send + 'static,
) -> Result<T, TaskError> {
    let meter = Meter(ctx.clone());
    let done = tokio::task::spawn_blocking(move || work(&meter)).await;
    if ctx.cancel.is_cancelled() {
        return Err(TaskError::Cancelled);
    }
    done.map_err(crate::failed)?
}

#[derive(Debug)]
pub(crate) struct Meter(TaskCtx);

impl Meter {
    pub(crate) fn folder(&self) -> &Path {
        &self.0.folder
    }

    pub(crate) fn check(&self) -> io::Result<()> {
        if self.0.cancel.is_cancelled() { Err(io::Error::other("cancelled")) } else { Ok(()) }
    }

    pub(crate) fn counted<R>(&self, inner: R) -> Counted<'_, R> {
        Counted { inner, meter: self, count: true }
    }

    pub(crate) fn checked<R>(&self, inner: R) -> Counted<'_, R> {
        Counted { inner, meter: self, count: false }
    }
}

#[derive(Debug)]
pub(crate) struct Counted<'a, R> {
    inner: R,
    meter: &'a Meter,
    count: bool,
}

impl<R: Read> Read for Counted<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.meter.check()?;
        let read = self.inner.read(buf)?;
        if self.count {
            self.meter.0.progress.advance(read as u64);
        }
        Ok(read)
    }
}

impl<R: Seek> Seek for Counted<'_, R> {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        self.inner.seek(pos)
    }
}
