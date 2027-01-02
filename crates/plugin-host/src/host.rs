//! The plugin imports and their per-call state, each checked against the grants. `Shared`: per-plugin resources;
//! `State`: one call's store; `link`: empty WASI context plus the interfaces of the plugin kind's world; `Files`:
//! open-file handles, never reused within a call, so plugins never see paths; `error`, `refused`, `failed`,
//! `cancelled`: error builders.

mod ai;
mod config;
mod fs;
mod http;
mod kv;
mod log;
mod run;
mod task;

use std::fmt;
use std::fs::File;
use std::path::PathBuf;
use std::sync::Arc;

use rmlx_plugin_api::host::fs::{Folder, Mode};
use rmlx_plugin_api::host::types::{self, Error, ErrorKind, FileHandle};
use rmlx_plugin_api::manifest::{Manifest, PluginKind};
use rmlx_store::Store;
use rmlx_tools::registry::Registry;
use rmlx_types::{Actor, Complete, TaskCtx};
use tokio::sync::{Mutex, Semaphore};
use wasmtime::component::{HasSelf, Linker, ResourceTable};
use wasmtime_wasi::{WasiCtx, WasiCtxView, WasiView};

use crate::grants::Grants;
use crate::runtime::{Limits, Log, MemoryCap};

pub(crate) struct Shared {
    pub(crate) manifest: Manifest,
    pub(crate) grants: Grants,
    pub(crate) limits: Limits,
    pub(crate) net: rmlx_net::Client,
    pub(crate) net_unfollowed: rmlx_net::Client,
    pub(crate) log: Log,
    pub(crate) calls: Semaphore,
    pub(crate) quick: Semaphore,
    pub(crate) data: PathBuf,
    pub(crate) store: Arc<dyn Store>,
    pub(crate) tools: Arc<Registry>,
    pub(crate) kv: Mutex<Option<usize>>,
    pub(crate) complete: Option<Arc<dyn Complete>>,
}

pub struct State {
    pub(crate) plugin: Arc<Shared>,
    pub(crate) task: Option<TaskCtx>,
    pub(crate) actor: Option<Actor>,
    pub(crate) files: Files,
    pub(crate) memory: MemoryCap,
    wasi: WasiCtx,
    table: ResourceTable,
}

impl State {
    pub(crate) fn new(plugin: Arc<Shared>, task: Option<TaskCtx>, actor: Option<Actor>, wasi: WasiCtx) -> Self {
        let memory = MemoryCap(plugin.limits.memory);
        Self { plugin, task, actor, files: Files::default(), memory, wasi, table: ResourceTable::new() }
    }
}

impl fmt::Debug for State {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("State").field("plugin", &self.plugin.manifest.name).field("task", &self.task).finish()
    }
}

impl WasiView for State {
    fn ctx(&mut self) -> WasiCtxView<'_> {
        WasiCtxView { ctx: &mut self.wasi, table: &mut self.table }
    }
}

impl types::Host for State {}

pub(crate) fn link(linker: &mut Linker<State>, kind: PluginKind) -> wasmtime::Result<()> {
    use rmlx_plugin_api::host::{ai, config, fs, http, kv, log, run, task};
    wasmtime_wasi::p2::add_to_linker_async(linker)?;
    types::add_to_linker::<_, HasSelf<State>>(linker, |state| state)?;
    http::add_to_linker::<_, HasSelf<State>>(linker, |state| state)?;
    run::add_to_linker::<_, HasSelf<State>>(linker, |state| state)?;
    fs::add_to_linker::<_, HasSelf<State>>(linker, |state| state)?;
    kv::add_to_linker::<_, HasSelf<State>>(linker, |state| state)?;
    config::add_to_linker::<_, HasSelf<State>>(linker, |state| state)?;
    log::add_to_linker::<_, HasSelf<State>>(linker, |state| state)?;
    if kind == PluginKind::Command {
        ai::add_to_linker::<_, HasSelf<State>>(linker, |state| state)?;
    }
    if !matches!(kind, PluginKind::Command | PluginKind::Search) {
        task::add_to_linker::<_, HasSelf<State>>(linker, |state| state)?;
    }
    Ok(())
}

#[derive(Debug)]
pub(crate) struct Open {
    pub(crate) file: File,
    pub(crate) path: PathBuf,
    pub(crate) folder: Option<Folder>,
    pub(crate) mode: Mode,
}

#[derive(Debug, Default)]
pub(crate) struct Files(Vec<Option<Open>>);

impl Files {
    pub(crate) fn insert(&mut self, open: Open) -> FileHandle {
        self.0.push(Some(open));
        FileHandle::try_from(self.0.len() - 1).unwrap_or(FileHandle::MAX)
    }

    pub(crate) fn get(&mut self, handle: FileHandle) -> Result<&mut Open, Error> {
        let open = self.0.get_mut(handle as usize).and_then(Option::as_mut);
        open.ok_or_else(|| refused(format!("file handle {handle} is not open")))
    }

    pub(crate) fn close(&mut self, handle: FileHandle) {
        if let Some(open) = self.0.get_mut(handle as usize) {
            *open = None;
        }
    }
}

pub(crate) fn error(kind: ErrorKind, key: &str, detail: impl Into<String>) -> Error {
    Error { kind, key: key.into(), args: Vec::new(), detail: detail.into() }
}

pub(crate) fn refused(detail: impl Into<String>) -> Error {
    error(ErrorKind::Refused, "plugin_refused", detail)
}

pub(crate) fn failed(detail: impl Into<String>) -> Error {
    error(ErrorKind::Failed, "plugin_failed", detail)
}

pub(crate) fn cancelled() -> Error {
    error(ErrorKind::Cancelled, "cancelled", "the task was cancelled")
}
