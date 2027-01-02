//! Seeds a finished torrent (`-d`) until its ratio or time limit, then deletes it keeping the files. `Seeding::seed`:
//! polls and reports seeding stats while holding the daemon lease.

use std::time::Duration;

use async_trait::async_trait;
use rmlx_types::{SeedLimits, Seeder, TaskCtx, TaskError};

use crate::control::Removal;
use crate::daemon::Session;
use crate::download::{next, torrent_stats};

#[derive(Debug)]
pub(crate) struct Seeding {
    session: Session,
    removal: Removal,
    tag: String,
}

impl Seeding {
    pub(crate) fn new(session: Session, removal: Removal, tag: String) -> Self {
        Self { session, removal, tag }
    }
}

#[async_trait]
impl Seeder for Seeding {
    async fn seed(self: Box<Self>, limits: SeedLimits, ctx: &TaskCtx) -> Result<(), TaskError> {
        let Self { session, removal, tag } = *self;
        let mut watch = session.watcher.watch(&tag);
        let end = loop {
            let torrent = match next(&mut watch, ctx).await {
                Ok(Some(torrent)) => torrent,
                Ok(None) => break Ok(()),
                Err(error) => break Err(error),
            };
            ctx.progress.update_detail(|d| d.torrent = Some(torrent_stats(&torrent)));
            let stopped = matches!(torrent.state.as_str(), "stoppedUP" | "pausedUP");
            let reached = limits.ratio.is_some_and(|limit| torrent.ratio >= limit)
                || limits.time.is_some_and(|limit| Duration::from_secs(torrent.seeding_time) >= limit);
            if stopped || reached {
                break Ok(());
            }
        };
        tracing::info!("Seeding stopped: {tag}");
        drop(watch);
        removal.remove(false).await;
        end
    }
}
