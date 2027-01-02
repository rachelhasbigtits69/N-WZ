//! The live tasks and their queue slots; only a task's driver changes its state. `Tasks::add`: admits and adds under
//! one lock; `cancel`, `promote`, `force_start`, `slot`, `granted`, `release`: queueing; `finish`: ends a task,
//! holding the merge lock until its folder is gone, trying again while Windows still has a file open, and first tells what a failed one has sent; `progressed`: marks
//! changed tasks.

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::SeqCst};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime};

use rmlx_store::Store;
use rmlx_types::{
    Event, Executor, Leech, Progress, Role, Sent, Settings, Snapshot, Source, State, TaskCtx, TaskError, TaskId,
    TaskSpec, TorrentStats, Uploaded, UserId,
};
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;
use tracing::{Instrument, info, warn};

use super::driver::drive;
use super::merge::Merges;
use super::merge::folder;
use super::{TaskInfo, info};
use crate::access::daily::Daily;
use crate::access::gates::{Load, Refusal};
use crate::clock::Clock;
use crate::core::{CoreError, Media};
use crate::runtime::events::Events;
use crate::runtime::files::StoredFiles;
use crate::runtime::lifecycle::persist;
use crate::runtime::pipeline::span;
use crate::runtime::prompts::Prompts;
use crate::runtime::queue::{Queue, Stage, Started};
use crate::vault::Vault;

const REMOVE_TRIES: u32 = 10;
const REMOVE_WAIT: Duration = Duration::from_millis(200);

pub(in crate::core) struct Live {
    pub(in crate::core) spec: TaskSpec,
    pub(in crate::core) resolved: Option<Source>,
    pub(in crate::core) role: Role,
    pub(in crate::core) telegram: Option<i64>,
    pub(in crate::core) state: State,
    pub(in crate::core) added: SystemTime,
    pub(in crate::core) ctx: TaskCtx,
    pub(in crate::core) slot: Arc<Notify>,
    pub(in crate::core) seeding_stopped: Option<TorrentStats>,
    pub(in crate::core) progress: Snapshot,
    pub(in crate::core) paid: Arc<AtomicU64>,
    pub(in crate::core) sent: Option<Sent>,
}

pub(in crate::core) struct Terms {
    pub(super) role: Role,
    pub(super) telegram: Option<i64>,
    pub(super) part_limit: u64,
    pub(super) paid: u64,
    pub(super) sent: Option<Sent>,
}

pub(in crate::core) struct Table {
    pub(in crate::core) next: u64,
    pub(in crate::core) live: HashMap<TaskId, Live>,
    pub(in crate::core) ended: VecDeque<TaskInfo>,
    pub(in crate::core) queue: Queue,
    pub(in crate::core) merges: Merges,
}

pub(in crate::core) struct Tasks {
    pub(in crate::core) store: Arc<dyn Store>,
    pub(in crate::core) events: Arc<Events>,
    pub(in crate::core) prompts: Arc<Prompts>,
    pub(in crate::core) downloads: PathBuf,
    pub(in crate::core) media: Media,
    pub(in crate::core) vault: Arc<Vault>,
    pub(in crate::core) clock: Arc<dyn Clock>,
    pub(in crate::core) daily: Daily,
    pub(in crate::core) table: Mutex<Table>,
    pub(in crate::core) moving: tokio::sync::Mutex<()>,
    pub(in crate::core) closing: AtomicBool,
}

impl Tasks {
    pub(in crate::core) fn lock(&self) -> MutexGuard<'_, Table> {
        self.table.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(in crate::core) fn owner(&self, id: TaskId) -> Option<UserId> {
        self.lock().live.get(&id).map(|l| l.spec.owner)
    }

    pub(super) fn owners(&self) -> Vec<(TaskId, UserId)> {
        self.lock().live.iter().map(|(&id, l)| (id, l.spec.owner)).collect()
    }

    pub(super) fn add(
        self: &Arc<Self>,
        executor: &Arc<dyn Executor>,
        mut spec: TaskSpec,
        settings: Arc<dyn Settings>,
        Terms { role, telegram, part_limit, paid, sent }: Terms,
        admit: impl FnOnce(Load) -> Result<(), Refusal>,
    ) -> Result<TaskId, CoreError> {
        if spec.opts.merge.is_some() && folder(&spec).is_some() {
            spec.opts.seed = None;
        }
        let mut table = self.lock();
        if self.closing.load(SeqCst) {
            return Err(CoreError::Closing);
        }
        let user = table.live.values().filter(|l| l.spec.owner == spec.owner).count();
        admit(Load { bot: table.live.len(), user }).map_err(CoreError::Refused)?;
        let id = TaskId(table.next);
        table.next += 1;
        let folder = self.downloads.join(id.to_string());
        let files = StoredFiles { store: Arc::clone(&self.store), owner: spec.owner, folder: folder.clone() };
        let leech = Leech::of(&spec, &*settings, part_limit);
        let ctx = TaskCtx {
            id,
            progress: Arc::new(Progress::default()),
            cancel: CancellationToken::new(),
            folder,
            settings,
            asker: Arc::clone(&self.prompts) as _,
            files: Arc::new(files),
            leech,
            media: self.media.thumbnailer.clone(),
            prober: self.media.prober.clone(),
            sessions: Some(Arc::clone(&self.vault) as _),
        };
        let cancel = ctx.cancel.clone();
        let added = self.clock.now();
        let live = Live {
            spec: spec.clone(),
            resolved: None,
            role,
            telegram,
            state: State::QueuedDownload,
            added,
            ctx,
            slot: Arc::default(),
            seeding_stopped: None,
            progress: Snapshot::default(),
            paid: Arc::new(AtomicU64::new(paid)),
            sent,
        };
        table.live.insert(id, live);
        table.merges.join(id, &spec);
        let started = table.queue.enter(id, Stage::Download, spec.opts.force);
        wake(&table, &started, None);
        tokio::spawn(drive(Arc::clone(self), Arc::clone(executor), id, spec, role, cancel));
        Ok(id)
    }

    pub(super) fn cancel(&self, id: TaskId) {
        if let Some(live) = self.lock().live.get(&id) {
            live.ctx.cancel.cancel();
        }
    }

    pub(in crate::core) fn promote(&self) {
        let mut table = self.lock();
        let started = table.queue.promote();
        wake(&table, &started, None);
    }

    pub(super) fn leave(&self, id: TaskId, stage: Stage) {
        let mut table = self.lock();
        let started = table.queue.leave(id, stage);
        wake(&table, &started, None);
    }

    pub(super) fn release(&self, id: TaskId) {
        let mut table = self.lock();
        let started = table.queue.step_aside(id);
        wake(&table, &started, None);
    }

    pub(in crate::core) fn progressed(&self) {
        if self.events.crowded() {
            return;
        }
        let mut table = self.lock();
        for (&id, live) in &mut table.live {
            let now = live.ctx.progress.snapshot();
            if now != live.progress {
                live.progress = now;
                self.events.emit(Event::TaskChanged(id));
            }
        }
    }

    pub(super) fn force_start(&self, id: TaskId, only: Option<Stage>) {
        let mut table = self.lock();
        let started = table.queue.force_start(id, only);
        wake(&table, &started, None);
    }

    pub(super) async fn slot(&self, id: TaskId, stage: Stage) -> Result<(), TaskError> {
        let (granted, slot, cancel) = {
            let mut table = self.lock();
            let force = table.live.get(&id).ok_or(TaskError::Cancelled)?.spec.opts.force;
            let started = table.queue.enter(id, stage, force);
            wake(&table, &started, Some(id));
            let live = table.live.get(&id).ok_or(TaskError::Cancelled)?;
            (started.contains(&(id, stage)), Arc::clone(&live.slot), live.ctx.cancel.clone())
        };
        if granted {
            return Ok(());
        }
        cancel.run_until_cancelled(slot.notified()).await.ok_or(TaskError::Cancelled)
    }

    pub(super) async fn granted(&self, id: TaskId) -> Result<(), TaskError> {
        let (slot, cancel) = {
            let table = self.lock();
            let live = table.live.get(&id).ok_or(TaskError::Cancelled)?;
            (Arc::clone(&live.slot), live.ctx.cancel.clone())
        };
        cancel.run_until_cancelled(slot.notified()).await.ok_or(TaskError::Cancelled)
    }

    pub(super) async fn finish(&self, id: TaskId, result: Result<Uploaded, TaskError>) {
        let merging = self.lock().live.get(&id).is_some_and(|l| l.spec.opts.merge.is_some());
        let moving = match merging.then(|| self.moving.lock()) {
            Some(lock) => Some(lock.await),
            None => None,
        };
        let live = {
            let mut table = self.lock();
            let started = table.queue.remove(id);
            wake(&table, &started, None);
            let live = table.live.remove(&id);
            if merging {
                table.merges.leave(id);
            }
            if let Some(live) = &live {
                if table.ended.len() >= self.events.capacity() {
                    table.ended.pop_front();
                }
                table.ended.push_back(info(id, live));
            }
            live
        };
        let Some(live) = live else { return };
        if self.closing.load(SeqCst) {
            return;
        }
        let (state, event) = match result {
            Ok(uploaded) => {
                let seeding_stopped = live.seeding_stopped;
                (State::Done, Event::TaskDone { task: id, uploaded, seeding_stopped })
            }
            Err(TaskError::Cancelled) => (State::Cancelled, Event::TaskCancelled(id)),
            Err(TaskError::Failed { key, args, links, .. }) => {
                (State::Failed, Event::TaskFailed { task: id, key, args, links, state: live.state })
            }
        };
        let end = async {
            info!(?state, "ended");
            self.persist(id, &live.spec, state, 0).await;
            for left in (0..REMOVE_TRIES).rev() {
                match tokio::fs::remove_dir_all(&live.ctx.folder).await {
                    Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                        if left == 0 {
                            warn!(%error, "the task's folder wasn't removed");
                        } else {
                            tokio::time::sleep(REMOVE_WAIT).await;
                        }
                    }
                    _ => break,
                }
            }
        };
        end.instrument(span(id, "core", "finish")).await;
        drop(moving);
        if let Some(Sent { name, size, uploaded, .. }) = live.sent.filter(|_| state != State::Done) {
            self.events.emit(Event::TaskPartSent { task: id, uploaded, name, size });
        }
        self.events.emit(event);
    }

    pub(super) async fn persist(&self, id: TaskId, spec: &TaskSpec, state: State, paid: u64) {
        let sent = self.lock().live.get(&id).and_then(|l| l.sent.clone());
        if let Err(error) = persist(&*self.store, id, spec, state, paid, sent).await {
            warn!(%error, ?state, "the task's state wasn't stored");
        }
    }
}

fn wake(table: &Table, started: &Started, entering: Option<TaskId>) {
    for (id, _) in started.iter().filter(|(id, _)| Some(*id) != entering) {
        if let Some(live) = table.live.get(id) {
            live.slot.notify_one();
        }
    }
}
