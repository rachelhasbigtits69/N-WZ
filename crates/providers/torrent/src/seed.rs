//! `-d ratio:time`: the finished torrent seeds until either limit, checked here since librqbit has none; no limit
//! seeds until cancelled. `Seeding::seed`: writes stats each second. Limit: after a pause the count under-reports
//! until it passes the previous maximum.

use std::time::Duration;

use async_trait::async_trait;
use rmlx_types::{SeedLimits, Seeder, TaskCtx, TaskError};
use tokio::time::Instant;

use crate::session::Guard;
use crate::stats::{ratio_milli, torrent_stats};

const TICK: Duration = Duration::from_secs(1);

#[derive(Debug)]
pub(crate) struct Seeding {
    guard: Guard,
    size: u64,
}

impl Seeding {
    pub(crate) fn new(guard: Guard, size: u64) -> Self {
        Self { guard, size }
    }
}

fn reached(limits: SeedLimits, uploaded: u64, size: u64, seeding: Duration) -> bool {
    let ratio = uploaded as f64 / size.max(1) as f64;
    limits.ratio.is_some_and(|limit| ratio >= limit) || limits.time.is_some_and(|limit| seeding >= limit)
}

#[async_trait]
impl Seeder for Seeding {
    async fn seed(self: Box<Self>, limits: SeedLimits, ctx: &TaskCtx) -> Result<(), TaskError> {
        let Self { guard, size } = *self;
        let torrent = match guard.engine().find(ctx.id) {
            Some(slot) => slot.torrent().await,
            None => None,
        };
        let Some(torrent) = torrent else { return Ok(()) };
        tracing::info!("Seeding started: {}", torrent.name().unwrap_or_default());
        let (start, mut uploaded) = (Instant::now(), 0);
        let end = loop {
            let stats = torrent.stats();
            uploaded = uploaded.max(stats.uploaded_bytes);
            let seeding = start.elapsed();
            let mut now = torrent_stats(&stats, size, seeding.as_secs());
            (now.uploaded, now.ratio_milli) = (uploaded, ratio_milli(uploaded, size));
            ctx.progress.update_detail(|d| d.torrent = Some(now));
            if reached(limits, uploaded, size, seeding) {
                break Ok(());
            }
            if ctx.cancel.run_until_cancelled(tokio::time::sleep(TICK)).await.is_none() {
                break Err(TaskError::Cancelled);
            }
        };
        tracing::info!("Seeding stopped: {}", torrent.name().unwrap_or_default());
        guard.remove(false).await;
        end
    }
}
