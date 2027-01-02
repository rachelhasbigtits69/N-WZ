//! Streams a byte range of a message's file into the task's existing file. `range`: sleeps off flood waits and resumes
//! where it stopped, optionally under the memory budget; `Meter`: counts progress and speed; `Stopped`: bytes written
//! before a failure.

use std::io::SeekFrom;
use std::ops::Range;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use rmlx_telegram::budget::Budget;
use rmlx_types::Progress;
use tokio::fs::OpenOptions;
use tokio::io::{AsyncSeekExt, AsyncWriteExt};
use tokio::time::Instant;
use tracing::warn;
use vaegram::types::Message;

use super::hyper::plan::CHUNK;

#[derive(Debug)]
pub(super) struct Meter {
    progress: Arc<Progress>,
    started: Instant,
    done: AtomicU64,
}

impl Meter {
    pub(super) fn new(progress: Arc<Progress>) -> Self {
        Self { progress, started: Instant::now(), done: AtomicU64::new(0) }
    }

    fn add(&self, bytes: u64) {
        self.progress.advance(bytes);
        let done = self.done.fetch_add(bytes, Ordering::Relaxed) + bytes;
        let secs = self.started.elapsed().as_secs_f64();
        if secs > 0.0 {
            self.progress.set_speed((done as f64 / secs) as u64);
        }
    }
}

#[derive(Debug)]
pub(super) struct Stopped {
    pub(super) done: u64,
    pub(super) error: vaegram::Error,
}

pub(super) async fn range(
    message: &Message,
    path: &Path,
    range: Range<u64>,
    meter: &Meter,
    budget: Option<&Budget>,
) -> Result<(), Stopped> {
    let mut at = range.start;
    loop {
        let Err(error) = stream(message, path, &mut at, range.end, meter, budget).await else { return Ok(()) };
        match error.flood_wait() {
            Some(wait) => {
                warn!(?wait, "flood wait while downloading from Telegram");
                tokio::time::sleep(wait).await;
            }
            None => return Err(Stopped { done: at - range.start, error }),
        }
    }
}

async fn stream(
    message: &Message,
    path: &Path,
    at: &mut u64,
    end: u64,
    meter: &Meter,
    budget: Option<&Budget>,
) -> Result<(), vaegram::Error> {
    if *at >= end {
        return Ok(());
    }
    let mut file = OpenOptions::new().write(true).open(path).await?;
    file.seek(SeekFrom::Start(*at)).await?;
    let mut download = message.download().offset(*at);
    if end != u64::MAX {
        download = download.limit(end - *at);
    }
    let mut chunks = download.stream();
    loop {
        let held = match budget {
            Some(budget) => Some(budget.reserve(CHUNK).await),
            None => None,
        };
        let Some(chunk) = chunks.next().await? else { break };
        file.write_all(&chunk).await?;
        file.flush().await?;
        let len = chunk.len() as u64;
        *at += len;
        meter.add(len);
        drop(held);
    }
    if end != u64::MAX && *at < end {
        return Err(std::io::Error::from(std::io::ErrorKind::UnexpectedEof).into());
    }
    Ok(())
}
