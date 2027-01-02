//! A file's bytes as the upload reads them, whole or one part's range, so splitting writes no part files.
//! `Body::open`: reader confined to the task folder, never through a link; `Meter`: counts progress, ignoring bytes
//! reread on retry; `Reader`: the `AsyncRead`.

use std::io::{self, SeekFrom};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::task::{Context, Poll};
use std::time::Instant;

use rmlx_tools::files;
use rmlx_types::{FileEntry, Progress};
use tokio::fs::File;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncSeekExt, ReadBuf, Take};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Body {
    folder: PathBuf,
    pub(crate) path: PathBuf,
    pub(crate) offset: u64,
    pub(crate) len: u64,
}

impl Body {
    pub(crate) fn of(entry: &FileEntry, folder: &Path) -> Self {
        let folder = folder.to_owned();
        match &entry.part {
            Some(part) => Self { folder, path: part.source.clone(), offset: part.offset, len: part.len },
            None => Self { folder, path: entry.path.clone(), offset: 0, len: entry.size },
        }
    }

    pub(crate) async fn open<'a>(&self, meter: &'a Meter) -> io::Result<Reader<'a>> {
        let mut file = File::from_std(files::beneath(&self.folder, &self.path)?);
        file.seek(SeekFrom::Start(self.offset)).await?;
        Ok(Reader { inner: file.take(self.len), meter, at: 0 })
    }
}

#[derive(Debug)]
pub(crate) struct Meter {
    progress: Arc<Progress>,
    started: Instant,
    furthest: AtomicU64,
}

impl Meter {
    pub(crate) fn new(progress: Arc<Progress>) -> Self {
        Self { progress, started: Instant::now(), furthest: AtomicU64::new(0) }
    }

    fn reach(&self, at: u64) {
        let before = self.furthest.fetch_max(at, Ordering::Relaxed);
        if at > before {
            self.progress.advance(at - before);
            let secs = self.started.elapsed().as_secs_f64();
            if secs > 0.0 {
                self.progress.set_speed((at as f64 / secs) as u64);
            }
        }
    }
}

#[derive(Debug)]
pub(crate) struct Reader<'a> {
    inner: Take<File>,
    meter: &'a Meter,
    at: u64,
}

impl AsyncRead for Reader<'_> {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        let before = buf.filled().len();
        let poll = Pin::new(&mut self.inner).poll_read(cx, buf);
        if matches!(poll, Poll::Ready(Ok(()))) {
            self.at += (buf.filled().len() - before) as u64;
            self.meter.reach(self.at);
        }
        poll
    }
}
