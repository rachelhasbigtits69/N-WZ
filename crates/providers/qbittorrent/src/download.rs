//! Adds a torrent tagged with the task id and watches it to the end. `download`; `read`: gets a linked torrent file, so
//! a dead link fails at once; `add`, `appear`, `next`: add and poll; `fetch`: metadata, file selection, queue slot,
//! then data; `torrent_timeout`, `dead`: dead torrents; `report`: progress; `finish`: seed on or remove, keeping files.

use std::path::PathBuf;
use std::time::Duration;

use rmlx_net::{Client, Url};
use rmlx_types::{
    DownloadJob, Downloaded, FileEntry, FileKind, FileSet, OptionValue, Source, TaskCtx, TaskError, TorrentStats,
};
use tokio::time::Instant;

use crate::api::{Add, Api, Torrent};
use crate::control::{self, Live, Removal, inside};
use crate::daemon::Session;
use crate::seed::Seeding;
use crate::watch::Watch;
use crate::{Qbit, failed};

const APPEAR: Duration = Duration::from_secs(60);
const READ: Duration = Duration::from_secs(30);
const MAX_TORRENT: u64 = 20 << 20;

pub(crate) async fn download(qbit: &Qbit, job: &DownloadJob, ctx: &TaskCtx) -> Result<Downloaded, TaskError> {
    let mut file = None;
    if let Source::Url(link) = &job.source {
        let url = Url::parse(link.expose()).map_err(|_| TaskError::failed("dl_qbit.bad_link", "not a URL"))?;
        rmlx_net::check_link(&url, job.role, qbit.allow_private_urls).await.map_err(|refused| {
            let reason = refused.to_string();
            TaskError::with_args("dl_qbit.refused", &[("reason", &reason)], reason.clone())
        })?;
        let read = tokio::time::timeout(READ, read(&url, job, qbit.allow_private_urls));
        file = match ctx.cancel.run_until_cancelled(read).await.ok_or(TaskError::Cancelled)? {
            Ok(read) => read?,
            Err(_) => None,
        };
    }
    let entry = qbit.tasks.enter(ctx.id);
    let session = ctx.cancel.run_until_cancelled(qbit.daemon.connect()).await.ok_or(TaskError::Cancelled)??;
    ctx.progress.update_detail(|d| d.engine.clone_from(&session.engine));
    let tag = ctx.id.to_string();
    let magnet = matches!(job.source, Source::Magnet(_));
    let held = !job.start.is_open() || entry.live.is_paused() || job.opts.select;
    let mut removal = Removal::new(std::sync::Arc::clone(&session.api), &tag);
    add(&session.api, job, file, ctx, &tag, held && !(magnet && job.opts.select)).await?;
    let mut watch = session.watcher.watch(&tag);
    let run = async {
        let torrent = appear(&mut watch, ctx).await?;
        removal.set_hash(&torrent.hash);
        entry.live.set_hash(&torrent.hash);
        fetch(&session.api, &mut watch, &entry.live, job, ctx, held).await
    };
    match run.await {
        Ok(done) => {
            drop(watch);
            finish(session, removal, &entry.live, job, ctx, &done).await
        }
        Err(error) => {
            removal.remove(true).await;
            Err(error)
        }
    }
}

fn folder(ctx: &TaskCtx) -> PathBuf {
    std::path::absolute(&ctx.folder).unwrap_or_else(|_| ctx.folder.clone())
}

async fn read(url: &Url, job: &DownloadJob, allow_private_urls: bool) -> Result<Option<Vec<u8>>, TaskError> {
    let Ok(client) = Client::guarded(job.role, allow_private_urls) else { return Ok(None) };
    let Ok(mut response) = client.get(url.as_str()).await else { return Ok(None) };
    if matches!(response.status().as_u16(), 404 | 410) {
        return Err(TaskError::failed("dl_http.not_found", format!("HTTP {}", response.status().as_u16())));
    }
    if !response.status().is_success() || response.content_length().is_some_and(|size| size > MAX_TORRENT) {
        return Ok(None);
    }
    let mut bytes = Vec::new();
    while let Ok(Some(chunk)) = response.chunk().await {
        bytes.extend_from_slice(&chunk);
        if bytes.len() as u64 > MAX_TORRENT {
            return Ok(None);
        }
    }
    Ok(bytes.starts_with(b"d").then_some(bytes))
}

async fn add(
    api: &Api,
    job: &DownloadJob,
    file: Option<Vec<u8>>,
    ctx: &TaskCtx,
    tag: &str,
    stopped: bool,
) -> Result<(), TaskError> {
    let savepath = folder(ctx).to_str().ok_or_else(|| failed("the task folder isn't UTF-8"))?.to_owned();
    let (link, file) = match &job.source {
        Source::Url(_) if file.is_some() => (None, file),
        Source::Url(link) => (Some(link.expose().to_owned()), None),
        Source::Magnet(link) => (Some(link.clone()), None),
        Source::TorrentFile(bytes) => (None, Some(bytes.clone())),
        _ => return Err(failed("not a link, magnet or .torrent file")),
    };
    let seed = job.opts.seed.unwrap_or_default();
    let add = Add {
        link,
        file,
        savepath,
        tag: tag.to_owned(),
        stopped,
        stop_at_metadata: job.opts.select && matches!(job.source, Source::Magnet(_)),
        ratio: seed.ratio,
        minutes: seed.minutes,
    };
    api.add(add).await.map_err(|error| {
        let error = error.to_string();
        TaskError::with_args("dl_qbit.add_failed", &[("error", &error)], error.clone())
    })
}

const UNREACHABLE: u32 = 20;

pub(crate) async fn next(watch: &mut Watch, ctx: &TaskCtx) -> Result<Option<Torrent>, TaskError> {
    let mut errors = 0;
    loop {
        let changed = ctx.cancel.run_until_cancelled(watch.seen.changed()).await;
        changed.ok_or(TaskError::Cancelled)?.map_err(|_| failed("qBittorrent stopped"))?;
        match watch.seen.borrow_and_update().clone() {
            None => {}
            Some(Ok(torrent)) => return Ok(torrent),
            Some(Err(error)) => {
                errors += 1;
                if errors >= UNREACHABLE {
                    return Err(failed(error));
                }
                tracing::warn!(%error, "qBittorrent unavailable");
            }
        }
    }
}

async fn appear(watch: &mut Watch, ctx: &TaskCtx) -> Result<Torrent, TaskError> {
    let wait = async {
        loop {
            if let Some(torrent) = next(watch, ctx).await? {
                return Ok(torrent);
            }
        }
    };
    let shown = tokio::time::timeout(APPEAR, wait).await;
    shown.unwrap_or_else(|_| {
        Err(TaskError::with_args("dl_qbit.add_failed", &[("error", "it did not start")], "not listed"))
    })
}

fn torrent_timeout(ctx: &TaskCtx) -> Option<Duration> {
    match ctx.settings.get("TORRENT_TIMEOUT") {
        Some(OptionValue::Int(secs @ 1..)) => Some(Duration::from_secs(secs.unsigned_abs())),
        _ => None,
    }
}

fn dead(timeout: Duration) -> TaskError {
    TaskError::failed("dl_qbit.dead", format!("no progress for {} s", timeout.as_secs()))
}

fn finished(torrent: &Torrent) -> bool {
    let up = matches!(
        torrent.state.as_str(),
        "uploading" | "stalledUP" | "queuedUP" | "forcedUP" | "stoppedUP" | "pausedUP"
    );
    up && torrent.amount_left == 0
}

async fn fetch(
    api: &Api,
    watch: &mut Watch,
    live: &Live,
    job: &DownloadJob,
    ctx: &TaskCtx,
    held: bool,
) -> Result<Torrent, TaskError> {
    if !held && !live.start() {
        api.run(&live.hash(), false).await.map_err(failed)?;
    }
    let timeout = torrent_timeout(ctx);
    let over = |since: Instant| timeout.filter(|&limit| since.elapsed() >= limit);
    let started = Instant::now();
    if job.opts.select {
        let files = loop {
            let files = api.files(&live.hash()).await.map_err(failed)?;
            if !files.is_empty() {
                break files;
            }
            let torrent = next(watch, ctx).await?.ok_or_else(gone)?;
            report(ctx, &torrent);
            match (torrent.state.as_str(), over(started)) {
                ("error", _) => return Err(no_space()),
                ("metaDL", Some(limit)) => return Err(dead(limit)),
                _ => {}
            }
        };
        api.run(&live.hash(), false).await.map_err(failed)?;
        job.fits(files.iter().map(|f| f.size).sum()).await?;
        live.set_files(files);
        control::ask(api, live, ctx).await?;
    }
    job.start.wait(ctx).await?;
    let started = Instant::now();
    if held && live.start() {
        api.run(&live.hash(), true).await.map_err(failed)?;
    }
    let mut stalled = Instant::now();
    let mut fits = false;
    loop {
        let torrent = next(watch, ctx).await?.ok_or_else(gone)?;
        report(ctx, &torrent);
        if !fits && ctx.progress.snapshot().total > 0 {
            job.fits(ctx.progress.outstanding()).await?;
            fits = true;
        }
        let hash = torrent.hash.as_str();
        match torrent.state.as_str() {
            "metaDL" => {
                stalled = Instant::now();
                match over(started) {
                    Some(limit) => return Err(dead(limit)),
                    None => _ = api.nudge("reannounce", hash).await,
                }
            }
            "stalledDL" => match over(stalled) {
                Some(limit) => return Err(dead(limit)),
                None => _ = api.nudge("reannounce", hash).await,
            },
            "missingFiles" => _ = api.nudge("recheck", hash).await,
            "error" => return Err(no_space()),
            _ if finished(&torrent) => return Ok(torrent),
            _ => stalled = Instant::now(),
        }
    }
}

fn no_space() -> TaskError {
    TaskError::failed("dl_qbit.no_space", "qBittorrent reports an error")
}

fn gone() -> TaskError {
    failed("the torrent was removed from qBittorrent")
}

fn report(ctx: &TaskCtx, torrent: &Torrent) {
    let metadata = matches!(torrent.state.as_str(), "metaDL" | "checkingResumeData");
    if !metadata {
        if torrent.size > 0 {
            ctx.progress.set_total(torrent.size);
        }
        ctx.progress.set_done(torrent.size.saturating_sub(torrent.amount_left));
    }
    ctx.progress.set_speed(torrent.dlspeed);
    let stats = torrent_stats(torrent);
    let name = if metadata { format!("[METADATA]{}", torrent.name) } else { torrent.name.clone() };
    ctx.progress.update_detail(|d| {
        d.name = name;
        d.torrent = Some(stats);
    });
}

pub(crate) fn torrent_stats(torrent: &Torrent) -> TorrentStats {
    let count = |n: u64| u32::try_from(n).unwrap_or(u32::MAX);
    TorrentStats {
        seeders: count(torrent.num_seeds),
        leechers: count(torrent.num_leechs),
        uploaded: torrent.uploaded,
        ratio_milli: (torrent.ratio.max(0.0) * 1000.0) as u32,
        upload_speed: torrent.upspeed,
        seeding_secs: torrent.seeding_time,
    }
}

async fn finish(
    session: Session,
    mut removal: Removal,
    live: &Live,
    job: &DownloadJob,
    ctx: &TaskCtx,
    done: &Torrent,
) -> Result<Downloaded, TaskError> {
    let folder = folder(ctx);
    let files = session.api.files(&done.hash).await.map_err(failed)?;
    let mut entries = Vec::new();
    for file in &files {
        let Some(path) = inside(&file.name) else {
            return Err(failed(format!("the torrent names a file outside its folder: {}", file.name)));
        };
        if file.priority != 0 {
            entries.push(FileEntry::new(path, file.size, FileKind::Other));
        } else if let Err(error) = tokio::fs::remove_file(folder.join(&path)).await
            && error.kind() != std::io::ErrorKind::NotFound
        {
            tracing::warn!("removing unselected {}: {error}", path.display());
        }
    }
    let size = entries.iter().map(|f| f.size).sum();
    ctx.progress.set_total(size);
    ctx.progress.set_done(size);
    ctx.progress.set_speed(0);
    let files = FileSet::from(entries);
    if job.opts.seed.is_some() {
        let seeding = Seeding::new(session, removal.take(), ctx.id.to_string());
        return Ok(Downloaded { files, seed: Some(Box::new(seeding)), more: None });
    }
    _ = session.api.run(&live.hash(), false).await;
    removal.remove(false).await;
    Ok(Downloaded::from(files))
}

#[cfg(test)]
mod tests;
