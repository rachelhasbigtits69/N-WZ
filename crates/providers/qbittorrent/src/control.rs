//! Each task's torrent and its controls (`TorrentControl`): pause, resume, stats, file selection and rename. `Tasks`,
//! `Live`: per-task state; `Removal`: deletes the torrent and tag, even when dropped by a cancel, trying again for a
//! while when qBittorrent is being started again; `inside`: rejects unsafe paths; `select`, `ask`: file priorities for
//! `-s`.

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use async_trait::async_trait;
use rmlx_types::{Answer, Prompt, PromptFile, Rename, TaskCtx, TaskError, TaskId, TorrentControl, TorrentStats};

use crate::api::{Api, ApiError, File};
use crate::{Qbit, failed};

const REMOVALS: u32 = 15;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Debug, Default)]
pub(crate) struct Live {
    hash: Mutex<String>,
    paused: AtomicBool,
    started: AtomicBool,
    files: Mutex<Vec<File>>,
}

impl Live {
    pub(crate) fn hash(&self) -> String {
        lock(&self.hash).clone()
    }

    pub(crate) fn set_hash(&self, hash: &str) {
        hash.clone_into(&mut lock(&self.hash));
    }

    pub(crate) fn is_paused(&self) -> bool {
        self.paused.load(Ordering::Relaxed)
    }

    pub(crate) fn start(&self) -> bool {
        self.started.store(true, Ordering::Relaxed);
        !self.is_paused()
    }

    pub(crate) fn set_files(&self, files: Vec<File>) {
        *lock(&self.files) = files;
    }
}

#[derive(Debug, Default)]
pub(crate) struct Tasks(Mutex<HashMap<TaskId, Arc<Live>>>);

#[derive(Debug)]
pub(crate) struct Entry<'a> {
    tasks: &'a Tasks,
    id: TaskId,
    pub(crate) live: Arc<Live>,
}

impl Drop for Entry<'_> {
    fn drop(&mut self) {
        lock(&self.tasks.0).remove(&self.id);
    }
}

impl Tasks {
    pub(crate) fn enter(&self, id: TaskId) -> Entry<'_> {
        let live = Arc::new(Live::default());
        lock(&self.0).insert(id, Arc::clone(&live));
        Entry { tasks: self, id, live }
    }

    pub(crate) fn find(&self, id: TaskId) -> Result<Arc<Live>, TaskError> {
        lock(&self.0).get(&id).cloned().ok_or_else(|| failed("the task has no qBittorrent torrent"))
    }
}

#[derive(Debug)]
pub(crate) struct Removal {
    api: Arc<Api>,
    tag: Option<String>,
    hash: Option<String>,
}

impl Removal {
    pub(crate) fn new(api: Arc<Api>, tag: &str) -> Self {
        Self { api, tag: Some(tag.to_owned()), hash: None }
    }

    pub(crate) fn set_hash(&mut self, hash: &str) {
        self.hash = Some(hash.to_owned());
    }

    pub(crate) fn take(&mut self) -> Self {
        Self { api: Arc::clone(&self.api), tag: self.tag.take(), hash: self.hash.take() }
    }

    pub(crate) async fn remove(mut self, files: bool) {
        if let Some(tag) = &self.tag {
            remove(&self.api, self.hash.clone(), tag, files).await;
        }
        self.tag = None;
    }
}

impl Drop for Removal {
    fn drop(&mut self) {
        if let Some(tag) = self.tag.take()
            && let Ok(runtime) = tokio::runtime::Handle::try_current()
        {
            let (api, hash) = (Arc::clone(&self.api), self.hash.take());
            runtime.spawn(async move { remove(&api, hash, &tag, true).await });
        }
    }
}

async fn remove(api: &Api, hash: Option<String>, tag: &str, files: bool) {
    for left in (0..REMOVALS).rev() {
        match delete(api, hash.clone(), tag, files).await {
            Ok(true) => break,
            Ok(false) if left == 0 => break,
            Err(error) if left == 0 => tracing::warn!(%error, "couldn't delete the torrent of task {tag}"),
            _ => tokio::time::sleep(Duration::from_secs(1)).await,
        }
    }
    _ = api.delete_tag(tag).await;
}

async fn delete(api: &Api, hash: Option<String>, tag: &str, files: bool) -> Result<bool, ApiError> {
    let hash = match hash {
        Some(hash) => Some(hash),
        None => api.info().await?.into_iter().find(|t| t.tagged(tag)).map(|t| t.hash),
    };
    match hash {
        Some(hash) => api.delete(&hash, files).await.map(|()| true),
        None => Ok(false),
    }
}

pub(crate) fn inside(name: &str) -> Option<PathBuf> {
    let path = Path::new(name);
    let ok = path.components().next().is_some() && path.components().all(|c| matches!(c, Component::Normal(_)));
    ok.then(|| path.to_path_buf())
}

fn prompt_files(live: &Live) -> Vec<PromptFile> {
    lock(&live.files).iter().map(|f| PromptFile { path: f.name.clone().into(), size: f.size }).collect()
}

pub(crate) async fn select(api: &Api, live: &Live, ctx: &TaskCtx, chosen: &[usize]) -> Result<(), TaskError> {
    let mut files = lock(&live.files).clone();
    if !chosen.iter().any(|&i| i < files.len()) {
        return Err(TaskError::failed("dl_qbit.none_selected", "no file of the torrent was selected"));
    }
    let (mut keep, mut skip) = (Vec::new(), Vec::new());
    for (i, file) in files.iter_mut().enumerate() {
        file.priority = i64::from(chosen.contains(&i));
        let list = if file.priority == 0 { &mut skip } else { &mut keep };
        list.push(i);
    }
    let hash = live.hash();
    if !skip.is_empty() {
        api.priority(&hash, &skip, 0).await.map_err(failed)?;
    }
    api.priority(&hash, &keep, 1).await.map_err(failed)?;
    ctx.progress.set_total(files.iter().filter(|f| f.priority != 0).map(|f| f.size).sum());
    live.set_files(files);
    Ok(())
}

pub(crate) async fn ask(api: &Api, live: &Live, ctx: &TaskCtx) -> Result<(), TaskError> {
    match ctx.ask(Prompt::SelectFiles(prompt_files(live))).await? {
        Answer::Selected(chosen) => select(api, live, ctx, &chosen).await,
        other => Err(TaskError::failed("dl_qbit.none_selected", format!("{other:?} selects no file"))),
    }
}

impl Qbit {
    async fn running(&self, ctx: &TaskCtx, running: bool) -> Result<(), TaskError> {
        let live = self.tasks.find(ctx.id)?;
        live.paused.store(!running, Ordering::Relaxed);
        if !live.started.load(Ordering::Relaxed) {
            return Ok(());
        }
        let api = self.daemon.api().await.ok_or_else(|| failed("qBittorrent isn't running"))?;
        api.run(&live.hash(), running).await.map_err(failed)
    }
}

#[async_trait]
impl TorrentControl for Qbit {
    async fn stats(&self, ctx: &TaskCtx) -> Result<TorrentStats, TaskError> {
        Ok(ctx.progress.snapshot().detail.torrent.unwrap_or_default())
    }

    async fn pause(&self, ctx: &TaskCtx) -> Result<(), TaskError> {
        self.running(ctx, false).await
    }

    async fn resume(&self, ctx: &TaskCtx) -> Result<(), TaskError> {
        self.running(ctx, true).await
    }

    async fn files(&self, ctx: &TaskCtx) -> Result<Vec<PromptFile>, TaskError> {
        Ok(self.tasks.find(ctx.id).map(|live| prompt_files(&live)).unwrap_or_default())
    }

    async fn select(&self, ctx: &TaskCtx, wanted: &[usize]) -> Result<(), TaskError> {
        let live = self.tasks.find(ctx.id)?;
        let api = self.daemon.api().await.ok_or_else(|| failed("qBittorrent isn't running"))?;
        select(&api, &live, ctx, wanted).await
    }

    fn renames(&self) -> bool {
        crate::rename::RENAMES
    }

    async fn rename(&self, ctx: &TaskCtx, renames: &[Rename]) -> Result<(), TaskError> {
        crate::rename::rename(self, ctx, renames).await
    }
}
