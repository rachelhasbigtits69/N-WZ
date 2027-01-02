//! Seeds a finished torrent in aria2 until its ratio, time or task limits. `Seeding`: holds the daemon lease;
//! `reached`: limit check; `seed`: writes stats each poll.

use std::time::Duration;

use async_trait::async_trait;
use rmlx_types::{SeedLimits, Seeder, TaskCtx, TaskError};
use tokio::time::Instant;

use crate::control::Gids;
use crate::daemon::Session;
use crate::follow::torrent_stats;

#[derive(Debug)]
pub(crate) struct Seeding {
    session: Session,
    gids: Gids,
    gid: String,
    size: u64,
}

impl Seeding {
    pub(crate) fn new(session: Session, gids: Gids, gid: String, size: u64) -> Self {
        Self { session, gids, gid, size }
    }
}

fn reached(limits: SeedLimits, uploaded: u64, size: u64, seeding: Duration) -> bool {
    let ratio = uploaded as f64 / size.max(1) as f64;
    limits.ratio.is_some_and(|limit| ratio >= limit) || limits.time.is_some_and(|limit| seeding >= limit)
}

#[async_trait]
impl Seeder for Seeding {
    async fn seed(self: Box<Self>, limits: SeedLimits, ctx: &TaskCtx) -> Result<(), TaskError> {
        let Self { session, gids, gid, size } = *self;
        let mut follow = session.poller.follow(&gid);
        let start = Instant::now();
        tracing::info!("Seeding started: {gid}");
        let end = loop {
            match ctx.cancel.run_until_cancelled(follow.polls.changed()).await {
                None => break Err(TaskError::Cancelled),
                Some(Err(_)) => break Ok(()),
                Some(Ok(())) => {}
            }
            let Some(Ok(status)) = follow.polls.borrow_and_update().clone() else { break Ok(()) };
            let seeding = start.elapsed();
            let stats = torrent_stats(&status, seeding.as_secs());
            ctx.progress.update_detail(|d| d.torrent = Some(stats));
            if status.status != "active" || reached(limits, status.upload_length, size, seeding) {
                break Ok(());
            }
        };
        tracing::info!("Seeding stopped: {gid}");
        drop(follow);
        gids.remove().await;
        end
    }
}
