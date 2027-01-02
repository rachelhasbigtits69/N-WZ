//! Adds a download to aria2 and takes it to the end; queued, selecting or paused tasks are added stopped. `download`:
//! the flow; `options`, `add`: request; `fetch`: metadata, selection, slot, data, a link's torrent being known only
//! after the slot; `finish`: keeps selected files, seeds or removes; `remove`: leftovers; `torrents_off`, `torrent`:
//! with `DISABLE_TORRENTS` a link's torrent or metalink isn't followed, and a torrent ends the task.

use std::collections::BTreeSet;
use std::path::Path;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use rmlx_net::Url;
use rmlx_tools::files;
use rmlx_types::{DownloadJob, Downloaded, FileEntry, FileKind, FileSet, OptionValue, Source, TaskCtx, TaskError};
use serde_json::{Map, Value, json};

use crate::control::{self, Gids};
use crate::daemon::Session;
use crate::follow::{Tracker, describe, finished, folder, is_metadata, relative, report};
use crate::rpc::{Rpc, Status};
use crate::seed::Seeding;
use crate::{Aria2, failed};

const TORRENT: u64 = 32 << 20;

pub(crate) async fn download(aria2: &Aria2, job: &DownloadJob, ctx: &TaskCtx) -> Result<Downloaded, TaskError> {
    if let Source::Url(link) = &job.source {
        let url = Url::parse(link.expose()).map_err(|_| TaskError::failed("dl_aria2.bad_link", "not a URL"))?;
        rmlx_net::check_link(&url, job.role, aria2.allow_private_urls).await.map_err(|refused| {
            let reason = refused.to_string();
            TaskError::with_args("dl_aria2.refused", &[("reason", &reason)], reason.clone())
        })?;
    }
    let entry = aria2.tasks.enter(ctx.id);
    let session = ctx.cancel.run_until_cancelled(aria2.daemon.connect()).await.ok_or(TaskError::Cancelled)??;
    ctx.progress.update_detail(|d| d.engine.clone_from(&session.engine));
    let rpc = session.poller.rpc().clone();
    let stopped = !job.start.is_open() || job.opts.select || entry.live.is_paused();
    let gid = add(&rpc, job, ctx, stopped).await?;
    let mut gids = Gids::new(rpc, &gid);
    entry.live.set_gid(&gid);
    let mut tracker = Tracker::new(&session.poller, &gid, entry.live.clone());
    match fetch(&mut tracker, &mut gids, job, ctx, stopped).await {
        Ok(done) if torrents_off(ctx) && torrent(&folder(ctx), &done).await => {
            drop(tracker);
            gids.remove().await;
            Err(TaskError::failed("gate.torrents_disabled", "the link led to a torrent"))
        }
        Ok(done) => finish(session, tracker, gids, job, ctx, &done).await,
        Err(error) => {
            drop(tracker);
            gids.remove().await;
            Err(error)
        }
    }
}

fn options(job: &DownloadJob, ctx: &TaskCtx, stopped: bool) -> Result<Map<String, Value>, TaskError> {
    let folder = folder(ctx);
    let dir = folder.to_str().ok_or_else(|| failed("the task folder isn't UTF-8"))?;
    let mut options = Map::new();
    options.insert("dir".into(), json!(dir));
    if let Some(name) = job.opts.name.as_deref().map(files::name).filter(|n| !n.is_empty()) {
        options.insert("out".into(), json!(name));
    }
    let mut headers: Vec<String> = job.opts.headers.iter().map(|(k, v)| format!("{k}: {}", v.expose())).collect();
    if let Some(auth) = job.opts.auth.as_ref().filter(|a| a.user.is_some() || a.password.is_some()) {
        let password = auth.password.as_ref().map(|p| p.expose()).unwrap_or_default();
        let login = format!("{}:{password}", auth.user.as_deref().unwrap_or_default());
        headers.push(format!("authorization: Basic {}", STANDARD.encode(login)));
    }
    if !headers.is_empty() {
        options.insert("header".into(), json!(headers));
    }
    if let Some(seed) = job.opts.seed {
        if let Some(ratio) = seed.ratio {
            options.insert("seed-ratio".into(), json!(ratio.to_string()));
        }
        if let Some(minutes) = seed.minutes {
            options.insert("seed-time".into(), json!(minutes.to_string()));
        }
    }
    if let Some(OptionValue::Int(secs @ 1..)) = ctx.settings.get("TORRENT_TIMEOUT") {
        options.insert("bt-stop-timeout".into(), json!(secs.to_string()));
    }
    if torrents_off(ctx) {
        options.insert("follow-torrent".into(), json!("false"));
        options.insert("follow-metalink".into(), json!("false"));
    }
    if stopped {
        let key = if matches!(job.source, Source::Magnet(_)) { "pause-metadata" } else { "pause" };
        options.insert(key.into(), json!("true"));
        if job.opts.select {
            options.insert("pause-metadata".into(), json!("true"));
        }
    }
    Ok(options)
}

async fn add(rpc: &Rpc, job: &DownloadJob, ctx: &TaskCtx, stopped: bool) -> Result<String, TaskError> {
    let options = Value::Object(options(job, ctx, stopped)?);
    let (method, params) = match &job.source {
        Source::Url(link) => ("aria2.addUri", vec![json!([link.expose()]), options]),
        Source::Magnet(link) => ("aria2.addUri", vec![json!([link]), options]),
        Source::TorrentFile(bytes) => ("aria2.addTorrent", vec![json!(STANDARD.encode(bytes)), json!([]), options]),
        _ => return Err(failed("not a link, magnet or .torrent file")),
    };
    let gid = rpc.call(method, params).await.map_err(failed)?;
    gid.as_str().map(str::to_owned).ok_or_else(|| failed("aria2 answered no gid"))
}

async fn fetch(
    tracker: &mut Tracker,
    gids: &mut Gids,
    job: &DownloadJob,
    ctx: &TaskCtx,
    stopped: bool,
) -> Result<Status, TaskError> {
    if !stopped && !tracker.live.start() {
        tracker.rpc().call("aria2.forcePause", vec![json!(tracker.gid())]).await.map_err(failed)?;
    }
    let mut status = loop {
        let status = tracker.next(gids, ctx).await?;
        if job.opts.select && status.bittorrent.is_some() {
            describe(ctx, &status);
        } else {
            report(ctx, &status);
        }
        if !is_metadata(&status) {
            break status;
        }
    };
    if status.bittorrent.is_some() {
        tracker.live.set_files(&status.files);
        if job.opts.select {
            job.fits(status.files.iter().map(|f| f.length).sum()).await?;
            control::ask(tracker.rpc(), &tracker.live, ctx).await?;
        }
    }
    job.start.wait(ctx).await?;
    let mut fits = status.bittorrent.is_some();
    if fits {
        job.fits(ctx.progress.outstanding()).await?;
    }
    if stopped && tracker.live.start() {
        tracker.rpc().call("aria2.unpause", vec![json!(tracker.gid())]).await.map_err(failed)?;
    }
    while !finished(&status) {
        status = tracker.next(gids, ctx).await?;
        let torrent = status.bittorrent.is_some() && !is_metadata(&status);
        if torrent && !fits && job.opts.select {
            describe(ctx, &status);
            if status.status != "paused" {
                tracker.rpc().call("aria2.forcePause", vec![json!(tracker.gid())]).await.map_err(failed)?;
            }
            tracker.live.set_files(&status.files);
            job.fits(status.files.iter().map(|f| f.length).sum()).await?;
            control::ask(tracker.rpc(), &tracker.live, ctx).await?;
            job.fits(ctx.progress.outstanding()).await?;
            fits = true;
            if tracker.live.start() {
                tracker.rpc().call("aria2.unpause", vec![json!(tracker.gid())]).await.map_err(failed)?;
            }
            continue;
        }
        report(ctx, &status);
        if torrent {
            if !fits {
                job.fits(ctx.progress.outstanding()).await?;
                fits = true;
            }
            tracker.live.set_files(&status.files);
        }
    }
    Ok(status)
}

async fn finish(
    session: Session,
    tracker: Tracker,
    mut gids: Gids,
    job: &DownloadJob,
    ctx: &TaskCtx,
    done: &Status,
) -> Result<Downloaded, TaskError> {
    let folder = &folder(ctx);
    let mut entries = Vec::new();
    for file in &done.files {
        let Some(path) = relative(folder, &file.path) else {
            gids.remove().await;
            return Err(failed(format!("aria2 wrote outside the task folder: {}", file.path)));
        };
        if file.selected {
            entries.push(FileEntry::new(path, file.length, FileKind::Other));
        } else {
            remove(folder, &path).await;
        }
    }
    let size = entries.iter().map(|f| f.size).sum();
    ctx.progress.set_total(size);
    ctx.progress.set_done(size);
    ctx.progress.set_speed(0);
    let files = FileSet::from(entries);
    let (rpc, gid) = (tracker.rpc().clone(), tracker.gid().to_owned());
    drop(tracker);
    if done.bittorrent.is_some() {
        if job.opts.seed.is_some() {
            if let Err(error) = rpc.call("aria2.changeOption", vec![json!(gid), json!({"max-upload-limit": "0"})]).await
            {
                tracing::error!(%error, "aria2 won't seed {gid}");
            }
            let seeding = Seeding::new(session, gids.take(), gid, size);
            return Ok(Downloaded { files, seed: Some(Box::new(seeding)), more: None });
        }
        _ = rpc.call("aria2.forcePause", vec![json!(gid)]).await;
    }
    gids.remove().await;
    let tops: BTreeSet<_> = files.files.iter().filter_map(|f| f.path.components().next()).collect();
    for top in tops {
        let mut control = top.as_os_str().to_owned();
        control.push(".aria2");
        remove(folder, Path::new(&control)).await;
    }
    Ok(Downloaded::from(files))
}

fn torrents_off(ctx: &TaskCtx) -> bool {
    ctx.settings.get("DISABLE_TORRENTS") == Some(OptionValue::Bool(true))
}

async fn torrent(folder: &Path, done: &Status) -> bool {
    for file in &done.files {
        let Some(path) = relative(folder, &file.path) else { continue };
        if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("torrent")) {
            return true;
        }
        if file.length > TORRENT {
            continue;
        }
        let bytes = tokio::fs::read(folder.join(path)).await.unwrap_or_default();
        let has = |text: &[u8]| bytes.windows(text.len()).any(|w| w == text);
        let xml = bytes.trim_ascii_start().starts_with(b"<") || bytes.starts_with(b"\xef\xbb\xbf<");
        if bytes.starts_with(b"d") && has(b"4:infod") || xml && has(b"<metalink") && has(b"torrent") {
            return true;
        }
    }
    false
}

async fn remove(folder: &Path, path: &Path) {
    if let Err(error) = tokio::fs::remove_file(folder.join(path)).await
        && error.kind() != std::io::ErrorKind::NotFound
    {
        tracing::warn!("removing {}: {error}", path.display());
    }
}

#[cfg(test)]
mod tests;
