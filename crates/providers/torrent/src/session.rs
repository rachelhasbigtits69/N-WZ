//! The one librqbit session and each task's torrent in it. `Engine`: starts it lazily; `slot`, `find`, `set_paused`,
//! `remove`: per task; `Slot`: its lock is held while adding, so a pause never races the add; `Guard`: removes the
//! torrent if dropped early, `keep_files` keeps the data.

use std::collections::HashMap;
use std::fmt;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use librqbit::api::TorrentIdOrHash;
use librqbit::dht::DhtPersistenceConfig;
use librqbit::{DhtSessionConfig, ListenerOptions, ManagedTorrent, Session, SessionOptions};
use rmlx_types::{TaskError, TaskId};
use tokio::sync::OnceCell;

use crate::select::Wanted;

pub(crate) type Handle = Arc<ManagedTorrent>;

pub(crate) fn failed(error: impl std::fmt::Display) -> TaskError {
    let error = format!("{error:#}");
    TaskError::with_args("torrent.failed", &[("error", &error)], error.clone())
}

#[derive(Debug, Clone)]
pub(crate) struct Config {
    pub(crate) data: PathBuf,
    pub(crate) public: bool,
}

pub(crate) struct Engine {
    config: Config,
    session: OnceCell<Arc<Session>>,
    slots: Mutex<HashMap<TaskId, Arc<Slot>>>,
}

impl fmt::Debug for Engine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Engine").field("config", &self.config).finish_non_exhaustive()
    }
}

impl Engine {
    pub(crate) fn new(config: Config) -> Self {
        Self { config, session: OnceCell::new(), slots: Mutex::default() }
    }

    pub(crate) async fn session(&self) -> Result<Arc<Session>, TaskError> {
        self.session.get_or_try_init(|| start(&self.config)).await.cloned()
    }

    fn started(&self) -> Option<Arc<Session>> {
        self.session.get().cloned()
    }

    pub(crate) fn slot(&self, task: TaskId) -> Arc<Slot> {
        Arc::clone(self.slots.lock().unwrap_or_else(PoisonError::into_inner).entry(task).or_default())
    }

    pub(crate) fn find(&self, task: TaskId) -> Option<Arc<Slot>> {
        self.slots.lock().unwrap_or_else(PoisonError::into_inner).get(&task).cloned()
    }

    pub(crate) async fn set_paused(&self, task: TaskId, paused: bool) -> Result<(), TaskError> {
        match self.find(task) {
            Some(slot) => slot.set_paused(paused, self.started()).await,
            None => Ok(()),
        }
    }

    pub(crate) async fn remove(&self, task: TaskId, files: bool) {
        let torrent = match self.find(task) {
            Some(slot) => slot.torrent().await,
            None => None,
        };
        if let (Some(torrent), Some(session)) = (torrent, self.started())
            && let Err(error) = session.delete(TorrentIdOrHash::Id(torrent.id()), files).await
        {
            tracing::warn!("removing torrent {}: {error:#}", torrent.id());
        }
        self.slots.lock().unwrap_or_else(PoisonError::into_inner).remove(&task);
    }
}

async fn start(config: &Config) -> Result<Arc<Session>, TaskError> {
    tokio::fs::create_dir_all(&config.data).await.map_err(failed)?;
    let dht = config.public.then(|| DhtSessionConfig {
        persistence: Some(DhtPersistenceConfig {
            config_filename: Some(config.data.join("dht.json")),
            ..DhtPersistenceConfig::default()
        }),
        ..DhtSessionConfig::default()
    });
    let listen_addr = match config.public {
        true => SocketAddr::from((Ipv6Addr::UNSPECIFIED, 0)),
        false => SocketAddr::from((Ipv4Addr::LOCALHOST, 0)),
    };
    let options = SessionOptions {
        dht,
        disable_trackers: !config.public,
        disable_local_service_discovery: !config.public,
        listen: Some(ListenerOptions { listen_addr, ..ListenerOptions::default() }),
        ..SessionOptions::default()
    };
    Session::new_with_opts(config.data.clone(), options).await.map_err(failed)
}

#[derive(Debug, Default)]
pub(crate) struct Slot {
    pub(crate) state: tokio::sync::Mutex<SlotState>,
}

#[derive(Default)]
pub(crate) struct SlotState {
    pub(crate) paused: bool,
    pub(crate) torrent: Option<Handle>,
    pub(crate) files: Vec<Wanted>,
    pub(crate) before: u64,
    pub(crate) after: u64,
}

impl fmt::Debug for SlotState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let torrent = self.torrent.as_ref().map(|t| t.id());
        f.debug_struct("SlotState").field("paused", &self.paused).field("torrent", &torrent).finish_non_exhaustive()
    }
}

impl Slot {
    async fn set_paused(&self, paused: bool, session: Option<Arc<Session>>) -> Result<(), TaskError> {
        let mut state = self.state.lock().await;
        if state.paused == paused {
            return Ok(());
        }
        state.paused = paused;
        let (Some(torrent), Some(session)) = (&state.torrent, session) else { return Ok(()) };
        if paused { session.pause(torrent).await } else { session.unpause(torrent).await }.map_err(failed)
    }

    pub(crate) async fn torrent(&self) -> Option<Handle> {
        self.state.lock().await.torrent.clone()
    }
}

#[derive(Debug)]
pub(crate) struct Guard {
    engine: Arc<Engine>,
    task: TaskId,
    files: bool,
    armed: bool,
}

impl Guard {
    pub(crate) fn new(engine: &Arc<Engine>, task: TaskId) -> Self {
        Self { engine: Arc::clone(engine), task, files: true, armed: true }
    }

    pub(crate) fn engine(&self) -> &Arc<Engine> {
        &self.engine
    }

    pub(crate) async fn remove(mut self, files: bool) {
        self.files = files;
        self.engine.remove(self.task, files).await;
        self.armed = false;
    }

    pub(crate) fn keep_files(mut self) -> Self {
        self.files = false;
        self
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        let (engine, task, files) = (Arc::clone(&self.engine), self.task, self.files);
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(async move { engine.remove(task, files).await });
        }
    }
}
