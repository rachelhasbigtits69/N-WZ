//! One task's driver, from download slot to end. `drive`: runs it, containing panics; `size_gate`, `size_gates`: size
//! and storage limits once size is known, rechecked after download; `gated`: the task as its limits see it, with the
//! torrent or NZB its link led to; `pay`: counts it towards the daily limits and stores how much; `Host` for `Tasks`:
//! context, slots, state changes stored before announced, `-m` merging; `keep`: stores what a streamed torrent has
//! sent.

use std::future::pending;
use std::panic::AssertUnwindSafe;
use std::path::PathBuf;
use std::pin::pin;
use std::sync::Arc;
use std::sync::atomic::Ordering::SeqCst;
use std::time::Duration;

use async_trait::async_trait;
use futures_util::FutureExt;
use futures_util::future::{Either, select};
use rmlx_types::{
    Destination, EngineHint, Event, Executor, FileSet, Role, Room, Sent, Source, State, TaskCtx, TaskError, TaskId,
    TaskSpec, TorrentStats,
};
use tokio_util::sync::CancellationToken;
use tracing::Instrument;

use super::room::Disk;
use super::table::Tasks;
use crate::access::daily::Bytes;
use crate::access::gates::{Refusal, check_size, check_storage, size_keys, switches};
use crate::runtime::pipeline::{Host, span};
use crate::runtime::queue::Stage;

pub(super) const SIZE_POLL: Duration = Duration::from_millis(250);

impl Tasks {
    pub(in crate::core) fn gated(&self, id: TaskId, spec: &TaskSpec) -> TaskSpec {
        let resolved = self.lock().live.get(&id).and_then(|l| l.resolved.clone());
        TaskSpec { source: resolved.unwrap_or_else(|| spec.source.clone()), ..spec.clone() }
    }

    async fn size_gate(&self, id: TaskId, spec: &TaskSpec, role: Role) -> Refusal {
        if role >= Role::Sudo {
            return pending().await;
        }
        loop {
            tokio::time::sleep(SIZE_POLL).await;
            let Some((ctx, state)) = self.lock().live.get(&id).map(|l| (l.ctx.clone(), l.state)) else { break };
            if !matches!(state, State::QueuedDownload | State::Downloading) {
                break;
            }
            let size = ctx.progress.snapshot().total;
            if size == 0 {
                continue;
            }
            let gates = async {
                let keys = size_keys(&self.gated(id, spec), &*ctx.settings);
                size_gates(&ctx, spec, &keys, role, size, 0).await?;
                self.pay(id, &ctx, spec, role, size, true).await
            };
            if let Err(refusal) = gates.await {
                ctx.cancel.cancel();
                return refusal;
            }
            break;
        }
        pending().await
    }

    async fn pay(
        &self,
        id: TaskId,
        ctx: &TaskCtx,
        spec: &TaskSpec,
        role: Role,
        size: u64,
        refuse: bool,
    ) -> Result<(), Refusal> {
        let Some(paid) = self.lock().live.get(&id).map(|l| Arc::clone(&l.paid)) else { return Ok(()) };
        let leech = matches!(spec.dest, Destination::Telegram { .. });
        let before = paid.load(SeqCst);
        self.daily.size(spec.owner, role, &*ctx.settings, Bytes { leech, size, paid: &paid, refuse }).await?;
        let state = self.lock().live.get(&id).map(|l| l.state);
        if let Some(state) = state.filter(|_| paid.load(SeqCst) > before && !self.closing.load(SeqCst)) {
            self.persist(id, spec, state, paid.load(SeqCst)).await;
        }
        Ok(())
    }
}

#[async_trait]
impl Host for Tasks {
    fn ctx(&self, id: TaskId) -> Option<TaskCtx> {
        self.lock().live.get(&id).map(|l| l.ctx.clone())
    }

    fn role(&self, id: TaskId) -> Role {
        self.lock().live.get(&id).map_or(Role::User, |l| l.role)
    }

    fn telegram(&self, id: TaskId) -> Option<i64> {
        self.lock().live.get(&id).and_then(|l| l.telegram)
    }

    fn dest(&self, id: TaskId) -> Option<Destination> {
        self.lock().live.get(&id).map(|l| l.spec.dest.clone())
    }

    async fn enter(&self, id: TaskId, state: State) {
        let (spec, paid) = {
            let table = self.lock();
            let Some(live) = table.live.get(&id).filter(|l| l.state.can_go_to(state)) else { return };
            (live.spec.clone(), live.paid.load(SeqCst))
        };
        if !self.closing.load(SeqCst) {
            self.persist(id, &spec, state, paid).await;
        }
        if let Some(live) = self.lock().live.get_mut(&id) {
            live.state = state;
        }
        self.events.emit(Event::TaskChanged(id));
    }

    async fn download_slot(&self, id: TaskId) -> Result<(), TaskError> {
        self.granted(id).await
    }

    async fn upload_slot(&self, id: TaskId) -> Result<(), TaskError> {
        self.slot(id, Stage::Upload).await
    }

    async fn next_round(&self, id: TaskId) -> Result<(), TaskError> {
        self.leave(id, Stage::Upload);
        self.slot(id, Stage::Download).await
    }

    fn room(self: Arc<Self>, id: TaskId, copies: bool) -> Option<Arc<dyn Room>> {
        Some(Arc::new(Disk { tasks: self, id, copies }))
    }

    fn resolved(&self, id: TaskId, source: &Source) {
        if let Some(live) = self.lock().live.get_mut(&id) {
            live.resolved = Some(source.clone());
        }
    }

    async fn downloaded(&self, id: TaskId, files: &FileSet) -> Result<(), TaskError> {
        let Some((ctx, spec, role)) = self.lock().live.get(&id).map(|l| (l.ctx.clone(), l.spec.clone(), l.role)) else {
            return Ok(());
        };
        let size = ctx.progress.snapshot().total.max(files.total_size());
        if spec.engine != EngineHint::Clone {
            let keys = size_keys(&self.gated(id, &spec), &*ctx.settings);
            size_gates(&ctx, &spec, &keys, role, size, size).await?;
        }
        self.pay(id, &ctx, &spec, role, size, spec.engine != EngineHint::Clone).await?;
        self.leave(id, Stage::Download);
        Ok(())
    }

    async fn merged(&self, ctx: &TaskCtx, spec: &TaskSpec, files: FileSet) -> Result<FileSet, TaskError> {
        self.merged(ctx, spec, files).await
    }

    fn sent(&self, id: TaskId) -> Option<Sent> {
        self.lock().live.get(&id).and_then(|l| l.sent.clone())
    }

    async fn keep(&self, id: TaskId, sent: Option<Sent>) {
        let (spec, state, paid) = {
            let mut table = self.lock();
            let Some(live) = table.live.get_mut(&id) else { return };
            live.sent = sent;
            (live.spec.clone(), live.state, live.paid.load(SeqCst))
        };
        if !self.closing.load(SeqCst) {
            self.persist(id, &spec, state, paid).await;
        }
    }

    async fn uploaded(&self, id: TaskId, sent: &Sent) {
        self.leave(id, Stage::Upload);
        let Sent { name, size, uploaded, .. } = sent.clone();
        self.events.emit(Event::TaskUploaded { task: id, uploaded, name, size });
    }

    async fn seeding_stopped(&self, id: TaskId, stats: TorrentStats) {
        if let Some(live) = self.lock().live.get_mut(&id) {
            live.seeding_stopped = Some(stats);
        }
    }
}

async fn size_gates(
    ctx: &TaskCtx,
    spec: &TaskSpec,
    keys: &[&str],
    role: Role,
    size: u64,
    written: u64,
) -> Result<(), Refusal> {
    if role >= Role::Sudo {
        return Ok(());
    }
    check_size(&*ctx.settings, role, keys, size)?;
    if spec.engine == EngineHint::Clone || switches::Task::from(spec).fits_any_disk() {
        return Ok(());
    }
    let archive = spec.opts.extract.is_some() || spec.opts.compress.is_some();
    let free = free_space(ctx.folder.clone()).await.saturating_add(written);
    check_storage(&*ctx.settings, role, size, free, archive)
}

pub(super) async fn free_space(path: PathBuf) -> u64 {
    let free = move || crate::stats::disk(&path).map_or(u64::MAX, |(free, ..)| free);
    tokio::task::spawn_blocking(free).await.unwrap_or(u64::MAX)
}

pub(super) async fn drive(
    tasks: Arc<Tasks>,
    executor: Arc<dyn Executor>,
    id: TaskId,
    spec: TaskSpec,
    role: Role,
    cancel: CancellationToken,
) {
    let run = async {
        if !tasks.closing.load(SeqCst) {
            let paid = tasks.lock().live.get(&id).map_or(0, |l| l.paid.load(SeqCst));
            let stored = tasks.persist(id, &spec, State::QueuedDownload, paid).instrument(span(id, "core", "queue"));
            cancel.run_until_cancelled(stored).await;
        }
        tasks.events.emit(Event::TaskAdded(id));
        let folder = tasks.downloads.join(id.to_string());
        tokio::fs::create_dir_all(&folder)
            .await
            .map_err(|e| TaskError::failed("core.unavailable", format!("{}: {e}", folder.display())))?;
        let execute = pin!(executor.execute(id, spec.clone()));
        match select(execute, pin!(tasks.size_gate(id, &spec, role))).await {
            Either::Left((result, _)) => result,
            Either::Right((refusal, execute)) => {
                execute.await.ok();
                Err(refusal.into())
            }
        }
    };
    let result = AssertUnwindSafe(run)
        .catch_unwind()
        .await
        .unwrap_or_else(|_| Err(TaskError::failed("pipeline.panicked", format!("task {id}"))));
    tasks.finish(id, result).await;
}
