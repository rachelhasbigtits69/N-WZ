//! librqbit's stats in the shape the status shows. `engine_name`: librqbit with its version; `torrent_stats`: peers,
//! ratio, upload speed; `ratio_milli`: ratio in thousandths; `have`: checked bytes on disk, `None` during the initial
//! check; `report`: updates task progress.

use librqbit::TorrentStatsState;
use rmlx_types::{TaskCtx, TorrentStats};

pub(crate) fn engine_name() -> String {
    format!("librqbit v{}", librqbit::version())
}

pub(crate) fn torrent_stats(stats: &librqbit::TorrentStats, size: u64, seeding_secs: u64) -> TorrentStats {
    let (seeders, live, upload_speed) = stats.live.as_ref().map_or((0, 0, 0), |live| {
        let peers = &live.snapshot.peer_stats;
        (peers.live_seeders, peers.live, live.upload_speed.as_bytes())
    });
    TorrentStats {
        seeders,
        leechers: live.saturating_sub(seeders),
        uploaded: stats.uploaded_bytes,
        ratio_milli: ratio_milli(stats.uploaded_bytes, size),
        upload_speed,
        seeding_secs,
    }
}

pub(crate) fn ratio_milli(uploaded: u64, size: u64) -> u32 {
    match size {
        0 => 0,
        size => u32::try_from(uploaded.saturating_mul(1000) / size).unwrap_or(u32::MAX),
    }
}

pub(crate) fn have(stats: &librqbit::TorrentStats) -> Option<u64> {
    matches!(stats.state, TorrentStatsState::Live | TorrentStatsState::Paused).then_some(stats.progress_bytes)
}

pub(crate) fn report(ctx: &TaskCtx, stats: &librqbit::TorrentStats, total: u64, before: u64) {
    if let Some(have) = have(stats) {
        ctx.progress.set_done(before + have.min(total));
    }
    ctx.progress.set_speed(stats.live.as_ref().map_or(0, |live| live.download_speed.as_bytes()));
    let torrent = torrent_stats(stats, total, 0);
    ctx.progress.update_detail(|d| d.torrent = Some(torrent));
}
