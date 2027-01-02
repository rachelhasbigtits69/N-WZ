//! A torrent from metadata to last piece: files are chosen and sized before it is added at the task's slot. `download`,
//! `fetch`: the flow; `Rest`: a torrent too big for the disk, fetched a few files at a time; `resume`: selects only the
//! files a restart left, once hash, indices and sizes match; `list`, `metadata`: info without adding; `inside`: torrent
//! paths must stay in the task folder; `add`: under the slot lock so pause can't race; `follow`: waits, with
//! dead-torrent timeout; `finish`: seed or remove.

use std::collections::HashSet;
use std::net::SocketAddr;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use bytes::Bytes;
use librqbit::storage::StorageFactoryExt;
use librqbit::{AddTorrent, AddTorrentOptions, AddTorrentResponse, ListOnlyResponse, Magnet, Session};
use rmlx_types::{
    CHANGED, DownloadJob, Downloaded, FileEntry, FileKind, FileSet, Left, More, OptionValue, Room, Seeder, Source,
    TaskCtx, TaskError, natural, readable,
};
use tokio::time::Instant;

use crate::names::{self, SafeNames};
use crate::seed::Seeding;
use crate::select::{self, Wanted};
use crate::session::{Engine, Guard, Handle, Slot, failed};
use crate::stats::{engine_name, have, report};

const TICK: Duration = Duration::from_millis(100);

pub(crate) async fn download(engine: &Arc<Engine>, job: &DownloadJob, ctx: &TaskCtx) -> Result<Downloaded, TaskError> {
    let slot = engine.slot(ctx.id);
    let guard = Guard::new(engine, ctx.id);
    match fetch(engine, &slot, job, ctx).await {
        Ok((files, more)) => {
            let mut done = finish(guard, job.opts.seed.is_some(), ctx, &slot, &files).await;
            done.more = more.map(|m| Box::new(m) as Box<dyn More>);
            Ok(done)
        }
        Err(error) => {
            guard.remove(true).await;
            Err(error)
        }
    }
}

async fn fetch(
    engine: &Arc<Engine>,
    slot: &Slot,
    job: &DownloadJob,
    ctx: &TaskCtx,
) -> Result<(Vec<Wanted>, Option<Rest>), TaskError> {
    let (what, peers, hint) = source(&job.source)?;
    ctx.progress.update_detail(|d| {
        d.engine = engine_name();
        d.name = format!("[METADATA]{hint}");
    });
    let session = cancellable(ctx, engine.session()).await??;
    let timeout = torrent_timeout(ctx);
    let listed = cancellable(ctx, within(timeout, list(&session, what, peers))).await???;
    let (name, base, mut files) = metadata(&listed, &hint)?;
    let hash = listed.info_hash.as_string();
    if let Some(left) = &job.left {
        resume(left, &hash, &mut files)?;
    }
    ctx.progress.update_detail(|d| d.name = name.clone());
    let total = job.left.as_ref().map_or_else(|| select::total(&files), |left| left.total);
    slot.state.lock().await.files = files;
    if job.opts.select && job.left.is_none() {
        select::ask(engine, slot, ctx).await?;
    } else {
        ctx.progress.set_total(total);
    }
    job.start.wait(ctx).await?;
    let mut rest = Rest {
        engine: Arc::clone(engine),
        name,
        hash,
        torrent: Listed { bytes: listed.torrent_bytes, peers: listed.seen_peers, folder: ctx.folder.join(base) },
        left: Vec::new(),
        room: job.room.clone(),
        most: job.opts.stream.map_or(usize::MAX, |n| n as usize),
        timeout,
        total: 0,
        count: 0,
    };
    if job.room.is_some() || job.opts.stream.is_some() || job.left.is_some() {
        let mut state = slot.state.lock().await;
        if state.files.iter().any(|f| f.selected) {
            let (mut wanted, unwanted): (Vec<_>, Vec<_>) = state.files.drain(..).partition(|f| f.selected);
            drop(state);
            wanted.sort_by(|a, b| natural(&a.path.to_string_lossy(), &b.path.to_string_lossy()));
            (rest.total, rest.count) = match &job.left {
                Some(left) => (left.total, left.count),
                None => (select::total(&wanted), wanted.len()),
            };
            rest.left = wanted;
            rest.claim(slot, ctx).await?;
            if rest.left.is_empty() {
                let mut state = slot.state.lock().await;
                state.files.extend(unwanted);
                state.files.sort_by_key(|f| f.index);
            }
        }
    }
    let torrent = add(&session, slot, &rest.torrent).await?;
    let files = follow(slot, &torrent, ctx, timeout).await?;
    Ok((files, (!rest.left.is_empty()).then_some(rest)))
}

#[derive(Debug)]
struct Listed {
    bytes: Bytes,
    peers: Vec<SocketAddr>,
    folder: PathBuf,
}

#[derive(Debug)]
struct Rest {
    engine: Arc<Engine>,
    name: String,
    hash: String,
    torrent: Listed,
    left: Vec<Wanted>,
    room: Option<Arc<dyn Room>>,
    most: usize,
    timeout: Option<Duration>,
    total: u64,
    count: usize,
}

impl Rest {
    async fn claim(&mut self, slot: &Slot, ctx: &TaskCtx) -> Result<(), TaskError> {
        let before = self.total - select::total(&self.left);
        let progress = &ctx.progress;
        progress.set_done(before);
        progress.set_goal(before);
        progress.set_total(self.total);
        let split = ctx.leech.filter(|l| !l.as_doc).map_or(u64::MAX, |l| l.split_size);
        let mut picked = Vec::new();
        let mut take = |free: u64| {
            picked = pick(&self.left, free, self.most, |size| if size > split { size.saturating_mul(2) } else { size });
            if picked.is_empty() {
                picked = pick(&self.left, free, 1, |size| size);
            }
            let size: u64 = picked.iter().map(|&i| self.left[i].size).sum();
            progress.set_goal(before + size);
            !picked.is_empty()
        };
        let free = match &self.room {
            Some(room) => room.claim(&mut take).await?,
            None => (!take(u64::MAX)).then_some(u64::MAX),
        };
        if let Some(free) = free {
            return Err(self.no_room(free));
        }
        let (mut now, mut later) = (Vec::new(), Vec::new());
        for (i, file) in std::mem::take(&mut self.left).into_iter().enumerate() {
            if picked.binary_search(&i).is_ok() { now.push(file) } else { later.push(file) }
        }
        self.left = later;
        if !self.left.is_empty() || before > 0 {
            let done = self.count - self.left.len() - now.len();
            let first = now.first().map(|f| f.path.to_string_lossy().into_owned()).unwrap_or_default();
            progress.update_detail(|d| {
                d.sub_name = first;
                d.count = (u32::try_from(done).unwrap_or(u32::MAX), u32::try_from(self.count).unwrap_or(u32::MAX));
            });
        }
        let mut state = slot.state.lock().await;
        (state.files, state.before, state.after) = (now, before, select::total(&self.left));
        Ok(())
    }

    fn no_room(&self, free: u64) -> TaskError {
        let Some(file) = self.left.iter().min_by_key(|f| f.size) else { return failed("no files left") };
        let name = file.path.file_name().unwrap_or_default().to_string_lossy();
        let args = [("name", &*name), ("size", &readable::size(file.size)), ("free", &readable::size(free))];
        TaskError::with_args("torrent.no_room", &args, format!("{} of {} files left", self.left.len(), self.count))
    }

    async fn round(&mut self, slot: &Slot, ctx: &TaskCtx) -> Result<Vec<Wanted>, TaskError> {
        ctx.progress.update_detail(|d| {
            d.engine = engine_name();
            d.name.clone_from(&self.name);
        });
        self.claim(slot, ctx).await?;
        let session = cancellable(ctx, self.engine.session()).await??;
        let torrent = add(&session, slot, &self.torrent).await?;
        follow(slot, &torrent, ctx, self.timeout).await
    }
}

fn resume(left: &Left, hash: &str, files: &mut [Wanted]) -> Result<(), TaskError> {
    let (whole, wanted) = (select::total(files), left.files.iter().copied().collect::<HashSet<_>>());
    files.iter_mut().for_each(|f| f.selected = wanted.contains(&f.index));
    let found = files.iter().filter(|f| f.selected).count();
    let same = left.torrent == hash && found > 0 && found == left.files.len();
    let sizes = (select::total(files)..=whole).contains(&left.total) && (found..=files.len()).contains(&left.count);
    if same && sizes { Ok(()) } else { Err(TaskError::failed(CHANGED, "the files left aren't of this torrent")) }
}

fn pick(files: &[Wanted], free: u64, most: usize, cost: impl Fn(u64) -> u64) -> Vec<usize> {
    let mut left = free;
    let fits = files.iter().enumerate().filter(|(_, file)| match left.checked_sub(cost(file.size)) {
        Some(rest) => {
            left = rest;
            true
        }
        None => false,
    });
    fits.map(|(i, _)| i).take(most).collect()
}

#[async_trait]
impl More for Rest {
    fn left(&self) -> Left {
        let files = self.left.iter().map(|f| f.index).collect();
        Left { torrent: self.hash.clone(), files, total: self.total, count: self.count }
    }

    async fn next(mut self: Box<Self>, ctx: &TaskCtx) -> Result<Downloaded, TaskError> {
        let slot = self.engine.slot(ctx.id);
        let guard = Guard::new(&self.engine, ctx.id);
        match self.round(&slot, ctx).await {
            Ok(files) => {
                let mut done = finish(guard, false, ctx, &slot, &files).await;
                done.more = (!self.left.is_empty()).then_some(self as Box<dyn More>);
                Ok(done)
            }
            Err(error) => {
                guard.remove(true).await;
                Err(error)
            }
        }
    }
}

fn source(source: &Source) -> Result<(AddTorrent<'static>, Vec<SocketAddr>, String), TaskError> {
    match source {
        Source::Magnet(link) => {
            let magnet = Magnet::parse(link).map_err(failed)?;
            let hint = magnet.name.clone().or_else(|| magnet.as_id20().map(|h| h.as_string())).unwrap_or_default();
            Ok((AddTorrent::from_url(link.clone()), magnet_peers(link), hint))
        }
        Source::TorrentFile(bytes) => Ok((AddTorrent::from_bytes(bytes.clone()), Vec::new(), String::new())),
        _ => Err(failed("not a magnet or a .torrent file")),
    }
}

fn magnet_peers(link: &str) -> Vec<SocketAddr> {
    let Ok(url) = url::Url::parse(link) else { return Vec::new() };
    url.query_pairs().filter(|(key, _)| key == "x.pe").filter_map(|(_, peer)| peer.parse().ok()).collect()
}

fn torrent_timeout(ctx: &TaskCtx) -> Option<Duration> {
    let secs = match ctx.settings.get("TORRENT_TIMEOUT")? {
        OptionValue::Int(secs) => u64::try_from(secs).ok()?,
        OptionValue::Float(secs) if secs.is_finite() && secs >= 1.0 => Duration::from_secs_f64(secs).as_secs(),
        _ => return None,
    };
    (secs > 0).then(|| Duration::from_secs(secs))
}

fn dead(timeout: Duration) -> TaskError {
    TaskError::failed("torrent.dead", format!("no progress for {} s", timeout.as_secs()))
}

async fn cancellable<T>(ctx: &TaskCtx, work: impl Future<Output = T>) -> Result<T, TaskError> {
    ctx.cancel.run_until_cancelled(work).await.ok_or(TaskError::Cancelled)
}

async fn within<T>(timeout: Option<Duration>, work: impl Future<Output = T>) -> Result<T, TaskError> {
    match timeout {
        Some(limit) => tokio::time::timeout(limit, work).await.map_err(|_| dead(limit)),
        None => Ok(work.await),
    }
}

async fn list(
    session: &Arc<Session>,
    add: AddTorrent<'static>,
    peers: Vec<SocketAddr>,
) -> Result<ListOnlyResponse, TaskError> {
    let options = AddTorrentOptions { list_only: true, initial_peers: Some(peers), ..AddTorrentOptions::default() };
    match session.add_torrent(add, Some(options)).await.map_err(failed)? {
        AddTorrentResponse::ListOnly(listed) => Ok(listed),
        _ => Err(failed("librqbit added a torrent it was asked only to list")),
    }
}

fn metadata(listed: &ListOnlyResponse, hint: &str) -> Result<(String, PathBuf, Vec<Wanted>), TaskError> {
    let info = &listed.info;
    let name = info.name().map_or_else(|| hint.to_owned(), |name| name.into_owned());
    let several = info.iter_file_details().nth(1).is_some();
    let folder = if cfg!(windows) { rmlx_tools::files::name(&name) } else { name.clone() };
    let base = if several { PathBuf::from(folder) } else { PathBuf::new() };
    let mut files = Vec::new();
    for ((index, file), stored) in info.iter_file_details().enumerate().zip(names::stored(info)) {
        let path = base.join(stored);
        if !inside(&path) {
            return Err(failed(format!("the torrent names a file outside its folder: {}", path.display())));
        }
        if !file.attrs().padding {
            files.push(Wanted { index, path, size: file.len, selected: true });
        }
    }
    Ok((name, base, files))
}

fn inside(path: &Path) -> bool {
    path.components().next().is_some() && path.components().all(|c| matches!(c, Component::Normal(_)))
}

async fn add(session: &Arc<Session>, slot: &Slot, listed: &Listed) -> Result<Handle, TaskError> {
    let mut state = slot.state.lock().await;
    let output_folder = listed.folder.to_str().ok_or_else(|| failed("the task folder isn't UTF-8"))?.to_owned();
    let options = AddTorrentOptions {
        paused: state.paused,
        only_files: Some(select::only_files(&state.files).into_iter().collect()),
        overwrite: true,
        output_folder: Some(output_folder),
        initial_peers: Some(listed.peers.clone()),
        storage_factory: cfg!(windows).then(|| SafeNames.boxed()),
        ..AddTorrentOptions::default()
    };
    match session.add_torrent(AddTorrent::from_bytes(listed.bytes.clone()), Some(options)).await.map_err(failed)? {
        AddTorrentResponse::Added(_, torrent) => Ok(state.torrent.insert(torrent).clone()),
        AddTorrentResponse::AlreadyManaged(..) => {
            Err(TaskError::failed("torrent.duplicate", "another task has the same torrent"))
        }
        AddTorrentResponse::ListOnly(_) => Err(failed("librqbit only listed a torrent it was asked to add")),
    }
}

async fn follow(
    slot: &Slot,
    torrent: &Handle,
    ctx: &TaskCtx,
    timeout: Option<Duration>,
) -> Result<Vec<Wanted>, TaskError> {
    let (mut most, mut moved) = (0, Instant::now());
    loop {
        cancellable(ctx, tokio::time::sleep(TICK)).await?;
        let stats = torrent.stats();
        if let Some(error) = &stats.error {
            return Err(failed(error));
        }
        let state = slot.state.lock().await;
        report(ctx, &stats, select::total(&state.files), state.before);
        if stats.finished {
            return Ok(state.files.clone());
        }
        let now = have(&stats).unwrap_or_default();
        if now > most || state.paused {
            (most, moved) = (most.max(now), Instant::now());
        } else if let Some(limit) = timeout.filter(|&limit| moved.elapsed() >= limit) {
            return Err(dead(limit));
        }
    }
}

async fn finish(guard: Guard, seed: bool, ctx: &TaskCtx, slot: &Slot, files: &[Wanted]) -> Downloaded {
    let size = select::total(files);
    let (before, after) = {
        let state = slot.state.lock().await;
        (state.before, state.after)
    };
    ctx.progress.set_total(before + size + after);
    ctx.progress.set_done(before + size);
    ctx.progress.set_speed(0);
    let seed: Option<Box<dyn Seeder>> = match seed {
        true => Some(Box::new(Seeding::new(guard.keep_files(), size))),
        false => {
            guard.remove(false).await;
            None
        }
    };
    select::remove_unselected(&ctx.folder, files).await;
    let entries = files.iter().filter(|f| f.selected).map(|f| FileEntry::new(&f.path, f.size, FileKind::Other));
    Downloaded { files: FileSet::from(entries.collect::<Vec<_>>()), seed, more: None }
}

#[cfg(test)]
mod tests {
    use super::{Wanted, inside, magnet_peers, pick};

    #[test]
    fn as_many_files_as_fit_are_taken_in_order() {
        let files: Vec<_> = [5, 50, 20, 10, 0]
            .iter()
            .enumerate()
            .map(|(index, &size)| Wanted { index, path: format!("{index}").into(), size, selected: true })
            .collect();
        assert_eq!(pick(&files, 1000, usize::MAX, |s| s), [0, 1, 2, 3, 4]);
        assert_eq!(pick(&files, 35, usize::MAX, |s| s), [0, 2, 3, 4], "one too large waits for more space");
        assert_eq!(pick(&files, 1000, 2, |s| s), [0, 1]);
        assert_eq!(pick(&files[1..3], 10, usize::MAX, |s| s), [0; 0]);
        assert_eq!(pick(&files, 60, usize::MAX, |s| if s > 15 { s * 2 } else { s }), [0, 2, 3, 4]);
    }

    #[test]
    fn a_torrent_path_never_leaves_the_task_folder() {
        assert!(inside("Show/S01/e1.mkv".as_ref()) && inside("a.iso".as_ref()));
        for path in ["", "../x", "Show/../../x", "/etc/passwd", "./x"] {
            assert!(!inside(path.as_ref()), "{path}");
        }
        #[cfg(windows)]
        assert!(!inside(r"C:\x".as_ref()) && !inside(r"\\host\share\x".as_ref()));
    }

    #[test]
    fn a_magnet_names_its_peers_with_x_pe() {
        let link = "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567&x.pe=127.0.0.1:6881\
                    &x.pe=%5B%3A%3A1%5D%3A7000&x.pe=tracker.example:1&dn=a";
        assert_eq!(magnet_peers(link), ["127.0.0.1:6881".parse().unwrap(), "[::1]:7000".parse().unwrap()]);
    }
}
