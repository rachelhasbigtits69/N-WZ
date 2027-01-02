//! Follows one task's download through aria2 polls. `Tracker::next`: moves on to followed gids, fails on errors;
//! `name`, `report`, `describe`, `torrent_stats`: progress; `folder`: must be absolute; `relative`: paths never leave
//! the task folder, and lack the dots and spaces Windows drops from the end of a name.

use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use rmlx_tools::files;
use rmlx_types::{TaskCtx, TaskError, TorrentStats};

use crate::control::{Gids, Live};
use crate::failed;
use crate::rpc::{Follow, Poller, Rpc, Status};

#[derive(Debug)]
pub(crate) struct Tracker {
    poller: Arc<Poller>,
    follow: Follow,
    pub(crate) live: Arc<Live>,
}

impl Tracker {
    pub(crate) fn new(poller: &Arc<Poller>, gid: &str, live: Arc<Live>) -> Self {
        Self { poller: Arc::clone(poller), follow: poller.follow(gid), live }
    }

    pub(crate) fn rpc(&self) -> &Rpc {
        self.poller.rpc()
    }

    pub(crate) fn gid(&self) -> &str {
        &self.follow.gid
    }

    pub(crate) async fn next(&mut self, gids: &mut Gids, ctx: &TaskCtx) -> Result<Status, TaskError> {
        loop {
            let changed = ctx.cancel.run_until_cancelled(self.follow.polls.changed()).await;
            changed.ok_or(TaskError::Cancelled)?.map_err(|_| failed("aria2's poller stopped"))?;
            let polled = self.follow.polls.borrow_and_update().clone();
            let status = match polled {
                None => continue,
                Some(Ok(status)) => status,
                Some(Err(error)) => return Err(failed(error)),
            };
            if let Some(next) = status.followed_by.first() {
                tracing::info!("Gid changed from {} to {next}", status.gid);
                gids.push(next);
                self.live.set_gid(next);
                self.follow = self.poller.follow(next);
                if self.live.held() {
                    self.rpc().call("aria2.forcePause", vec![next.as_str().into()]).await.map_err(failed)?;
                }
                continue;
            }
            match status.status.as_str() {
                "error" if status.error_code == "7" => {
                    return Err(TaskError::failed("dl_aria2.dead", "stopped by bt-stop-timeout"));
                }
                "error" => {
                    let error = status.error_message.unwrap_or_default().replace(['<', '>'], " ");
                    return Err(failed(error));
                }
                "removed" => return Err(TaskError::failed("dl_aria2.dead", "the download was stopped")),
                _ => return Ok(status),
            }
        }
    }
}

pub(crate) fn is_metadata(status: &Status) -> bool {
    status.files.iter().any(|f| f.path.starts_with("[METADATA]"))
}

pub(crate) fn finished(status: &Status) -> bool {
    status.status == "complete" || (status.bittorrent.is_some() && status.seeder)
}

pub(crate) fn name(status: &Status) -> String {
    if let Some(info) = status.bittorrent.as_ref().and_then(|b| b.info.as_ref()).filter(|i| !i.name.is_empty()) {
        return info.name.clone();
    }
    let Some(first) = status.files.first() else { return String::new() };
    if first.path.starts_with("[METADATA]") {
        return first.path.clone();
    }
    relative(Path::new(&status.dir), &first.path)
        .and_then(|p| p.components().next().map(|c| c.as_os_str().to_string_lossy().into_owned()))
        .unwrap_or_default()
}

pub(crate) fn folder(ctx: &TaskCtx) -> PathBuf {
    std::path::absolute(&ctx.folder).unwrap_or_else(|_| ctx.folder.clone())
}

pub(crate) fn relative(folder: &Path, path: &str) -> Option<PathBuf> {
    let inner = Path::new(path).strip_prefix(folder).ok()?;
    let ok = inner.components().next().is_some() && inner.components().all(|c| matches!(c, Component::Normal(_)));
    ok.then(|| inner.iter().map(|part| part.to_str().map_or(part, |p| files::folder(p).as_ref())).collect())
}

pub(crate) fn torrent_stats(status: &Status, seeding_secs: u64) -> TorrentStats {
    let ratio = status.upload_length.saturating_mul(1000) / status.completed_length.max(1);
    TorrentStats {
        seeders: u32::try_from(status.num_seeders).unwrap_or(u32::MAX),
        leechers: u32::try_from(status.connections).unwrap_or(u32::MAX),
        uploaded: status.upload_length,
        ratio_milli: u32::try_from(ratio).unwrap_or(u32::MAX),
        upload_speed: status.upload_speed,
        seeding_secs,
    }
}

pub(crate) fn report(ctx: &TaskCtx, status: &Status) {
    if !is_metadata(status) {
        if status.total_length > 0 {
            ctx.progress.set_total(status.total_length);
        }
        ctx.progress.set_done(status.completed_length);
        ctx.progress.set_speed(status.download_speed);
    }
    describe(ctx, status);
}

pub(crate) fn describe(ctx: &TaskCtx, status: &Status) {
    let torrent = status.bittorrent.is_some().then(|| torrent_stats(status, 0));
    let name = name(status);
    ctx.progress.update_detail(|d| {
        if !name.is_empty() {
            d.name = name;
        }
        if !is_metadata(status) {
            d.torrent = torrent;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::relative;

    #[test]
    fn a_path_from_aria2_stays_in_the_task_folder() {
        let folder = std::path::Path::new("/d/task");
        assert_eq!(relative(folder, "/d/task/Show/e1.mkv"), Some("Show/e1.mkv".into()));
        for path in ["/d/task", "/d/task/../x", "/d/other/x", "relative/x"] {
            assert_eq!(relative(folder, path), None, "{path}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_name_is_the_one_windows_stored() {
        let folder = std::path::Path::new("D:/task");
        assert_eq!(relative(folder, "D:/task/Vol. 1./a end. "), Some("Vol. 1/a end".into()));
    }
}
