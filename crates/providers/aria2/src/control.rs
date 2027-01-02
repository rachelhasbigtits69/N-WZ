//! Each task's live aria2 state and its torrent controls. `Live`, `Tasks`: per-task gid, pause and files; `Gids`:
//! every gid used, removed even if dropped; `select`, `ask`: file choice, aria2 counts from 1; `stats`, `pause`,
//! `resume`, `files`.

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use async_trait::async_trait;
use rmlx_types::{Answer, Prompt, PromptFile, TaskCtx, TaskError, TaskId, TorrentControl, TorrentStats};
use serde_json::json;

use crate::follow::{folder, relative};
use crate::rpc::{File, Rpc};
use crate::{Aria2, failed};

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Debug, Default)]
pub(crate) struct Live {
    gid: Mutex<String>,
    paused: AtomicBool,
    started: AtomicBool,
    files: Mutex<Vec<File>>,
}

impl Live {
    pub(crate) fn gid(&self) -> String {
        lock(&self.gid).clone()
    }

    pub(crate) fn set_gid(&self, gid: &str) {
        gid.clone_into(&mut lock(&self.gid));
    }

    pub(crate) fn is_paused(&self) -> bool {
        self.paused.load(Ordering::Relaxed)
    }

    pub(crate) fn held(&self) -> bool {
        self.started.load(Ordering::Relaxed) && self.paused.load(Ordering::Relaxed)
    }

    pub(crate) fn start(&self) -> bool {
        self.started.store(true, Ordering::Relaxed);
        !self.paused.load(Ordering::Relaxed)
    }

    pub(crate) fn set_files(&self, files: &[File]) {
        files.clone_into(&mut lock(&self.files));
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

    fn find(&self, id: TaskId) -> Result<Arc<Live>, TaskError> {
        lock(&self.0).get(&id).cloned().ok_or_else(|| failed("the task has no aria2 download"))
    }
}

#[derive(Debug)]
pub(crate) struct Gids {
    rpc: Rpc,
    gids: Vec<String>,
}

impl Gids {
    pub(crate) fn new(rpc: Rpc, gid: &str) -> Self {
        Self { rpc, gids: vec![gid.to_owned()] }
    }

    pub(crate) fn push(&mut self, gid: &str) {
        self.gids.push(gid.to_owned());
    }

    pub(crate) fn take(&mut self) -> Self {
        Self { rpc: self.rpc.clone(), gids: std::mem::take(&mut self.gids) }
    }

    pub(crate) async fn remove(mut self) {
        remove(&self.rpc, &self.gids).await;
        self.gids.clear();
    }
}

impl Drop for Gids {
    fn drop(&mut self) {
        if !self.gids.is_empty()
            && let Ok(runtime) = tokio::runtime::Handle::try_current()
        {
            let (rpc, gids) = (self.rpc.clone(), std::mem::take(&mut self.gids));
            runtime.spawn(async move { remove(&rpc, &gids).await });
        }
    }
}

async fn remove(rpc: &Rpc, gids: &[String]) {
    for gid in gids {
        if rpc.call("aria2.forceRemove", vec![json!(gid)]).await.is_err() {
            _ = rpc.call("aria2.removeDownloadResult", vec![json!(gid)]).await;
        }
    }
}

pub(crate) async fn select(rpc: &Rpc, live: &Live, ctx: &TaskCtx, chosen: &[usize]) -> Result<(), TaskError> {
    let mut files = lock(&live.files).clone();
    if !chosen.iter().any(|&i| i < files.len()) {
        return Err(TaskError::failed("dl_aria2.none_selected", "no file of the torrent was selected"));
    }
    for (i, file) in files.iter_mut().enumerate() {
        file.selected = chosen.contains(&i);
    }
    let list: Vec<String> = files.iter().filter(|f| f.selected).map(|f| f.index.to_string()).collect();
    let option = json!({"select-file": list.join(",")});
    rpc.call("aria2.changeOption", vec![json!(live.gid()), option]).await.map_err(failed)?;
    ctx.progress.set_total(files.iter().filter(|f| f.selected).map(|f| f.length).sum());
    live.set_files(&files);
    Ok(())
}

pub(crate) async fn ask(rpc: &Rpc, live: &Live, ctx: &TaskCtx) -> Result<(), TaskError> {
    match ctx.ask(Prompt::SelectFiles(prompt_files(live, &folder(ctx)))).await? {
        Answer::Selected(chosen) => select(rpc, live, ctx, &chosen).await,
        other => Err(TaskError::failed("dl_aria2.none_selected", format!("{other:?} selects no file"))),
    }
}

fn prompt_files(live: &Live, folder: &Path) -> Vec<PromptFile> {
    let files = lock(&live.files);
    files
        .iter()
        .map(|f| PromptFile {
            path: relative(folder, &f.path).unwrap_or_else(|| f.path.clone().into()),
            size: f.length,
        })
        .collect()
}

impl Aria2 {
    async fn call(&self, method: &str, ctx: &TaskCtx) -> Result<(), TaskError> {
        let gid = self.tasks.find(ctx.id)?.gid();
        let rpc = self.daemon.rpc().await.ok_or_else(|| failed("aria2 isn't running"))?;
        rpc.call(method, vec![json!(gid)]).await.map(drop).map_err(failed)
    }
}

#[async_trait]
impl TorrentControl for Aria2 {
    async fn stats(&self, ctx: &TaskCtx) -> Result<TorrentStats, TaskError> {
        Ok(ctx.progress.snapshot().detail.torrent.unwrap_or_default())
    }

    async fn pause(&self, ctx: &TaskCtx) -> Result<(), TaskError> {
        let live = self.tasks.find(ctx.id)?;
        live.paused.store(true, Ordering::Relaxed);
        if live.started.load(Ordering::Relaxed) { self.call("aria2.forcePause", ctx).await } else { Ok(()) }
    }

    async fn resume(&self, ctx: &TaskCtx) -> Result<(), TaskError> {
        let live = self.tasks.find(ctx.id)?;
        live.paused.store(false, Ordering::Relaxed);
        if live.started.load(Ordering::Relaxed) { self.call("aria2.unpause", ctx).await } else { Ok(()) }
    }

    async fn files(&self, ctx: &TaskCtx) -> Result<Vec<PromptFile>, TaskError> {
        Ok(self.tasks.find(ctx.id).map(|live| prompt_files(&live, &folder(ctx))).unwrap_or_default())
    }

    async fn select(&self, ctx: &TaskCtx, wanted: &[usize]) -> Result<(), TaskError> {
        let live = self.tasks.find(ctx.id)?;
        let rpc = self.daemon.rpc().await.ok_or_else(|| failed("aria2 isn't running"))?;
        select(&rpc, &live, ctx, wanted).await
    }
}
