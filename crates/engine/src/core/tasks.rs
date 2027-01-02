//! Task operations through the door. `submit`: checks and adds a task; `resume`: the same for one a restart cut off,
//! which the daily limits have counted already and which may have sent some of its files; `cancel`, `cancel_all`,
//! `force_start`, `list`: by role; `answer`: owner or sudo, passphrases owner-only; `confirm`: cards, answered only by
//! their user in person; `task`, `ended`, `torrent`: no role check, never for user requests; `TaskInfo::json`: omits
//! links and passwords.

use std::sync::Arc;
use std::sync::atomic::Ordering::SeqCst;
use std::time::{Instant, SystemTime};

use rmlx_store::StoredTask;
use rmlx_types::{
    Actor, Answer, BOT_PART_LIMIT, ChatRef, Destination, Downloader, EngineHint, FileSet, Origin, Prompt, PromptId,
    Settings, Snapshot, Source, State, Surface, TaskCtx, TaskId, TaskOptions, TaskSpec, TgTarget, UploadJob, UserId,
};
use serde::Serialize;

use self::table::{Live, Terms};
use super::{Core, CoreError};
use crate::access::gates::{Refusal, switches};
use crate::access::{allowlist, borrowed};
use crate::runtime::files::Lookup;
use crate::runtime::hosts;
use crate::runtime::prompts::AnswerError;
use crate::runtime::queue::Stage;
use crate::runtime::resolve;

mod driver;
pub(in crate::core) mod merge;
mod room;
pub(super) mod table;

#[derive(Debug, Clone, PartialEq)]
pub struct TaskInfo {
    pub id: TaskId,
    pub owner: UserId,
    pub state: State,
    pub progress: Snapshot,
    pub origin: Origin,
    pub mode: TaskMode,
    pub engine: EngineHint,
    pub source: Source,
    pub dest: Destination,
    pub opts: TaskOptions,
    pub name: String,
    pub added: SystemTime,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskMode {
    Mirror,
    Leech,
}

impl TaskMode {
    #[must_use]
    pub const fn of(dest: &Destination) -> Self {
        if matches!(dest, Destination::Telegram { .. }) { Self::Leech } else { Self::Mirror }
    }
}

#[derive(Debug, Serialize)]
pub struct TaskJson {
    pub id: u64,
    pub owner: u64,
    pub state: State,
    pub done: u64,
    pub total: u64,
    pub speed: u64,
    pub mode: &'static str,
    pub engine: EngineHint,
    pub name: String,
    pub added: u64,
}

impl TaskInfo {
    #[must_use]
    pub fn json(&self) -> TaskJson {
        TaskJson {
            id: self.id.0,
            owner: self.owner.0,
            state: self.state,
            done: self.progress.done,
            total: self.progress.total,
            speed: self.progress.speed,
            mode: match self.mode {
                TaskMode::Mirror => "mirror",
                TaskMode::Leech => "leech",
            },
            engine: self.engine.clone(),
            name: self.name.clone(),
            added: self.added.duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs()),
        }
    }
}

impl Core {
    pub async fn submit(&self, actor: &Actor, chat: Option<ChatRef>, spec: TaskSpec) -> Result<TaskId, CoreError> {
        self.start(actor, chat, spec, None).await
    }

    pub async fn resume(&self, actor: &Actor, chat: Option<ChatRef>, task: &StoredTask) -> Result<TaskId, CoreError> {
        self.start(actor, chat, task.spec.clone(), Some(task)).await
    }

    async fn start(
        &self,
        actor: &Actor,
        chat: Option<ChatRef>,
        mut spec: TaskSpec,
        stored: Option<&StoredTask>,
    ) -> Result<TaskId, CoreError> {
        let role = self.check(actor, &self.ops.submit, Some(spec.owner), chat).await?;
        if self.tasks.closing.load(SeqCst) {
            return Err(CoreError::Closing);
        }
        unresolved(&spec.dest).map_or(Ok(()), |flag| {
            Err(CoreError::Refused(Refusal::new("gate.unresolved_destination", &[("flag", flag.to_owned())])))
        })?;
        let settings = Arc::new(self.config.user(spec.owner).await?);
        switches::check(&(&spec).into(), &*settings).map_err(CoreError::Refused)?;
        match &spec.engine {
            EngineHint::Clone => {
                self.cloners.pick(None, |c| c.accepts(&spec.source, &spec.dest))?;
            }
            EngineHint::Named(id) if id == resolve::SEEDR => {}
            _ => {
                self.downloaders.downloader(&spec, &*settings)?;
            }
        }
        self.gates.hooks(&spec, role).await.map_err(CoreError::Refused)?;
        borrowed::own_tokens(&mut spec, &*settings);
        if let Destination::Hosts(names) = &mut spec.dest {
            if names.is_empty() {
                *names = hosts::names(&*settings);
            }
            hosts::check(names, &self.uploaders, &*settings).map_err(CoreError::Refused)?;
        }
        borrowed::check(&spec, role).map_err(CoreError::Refused)?;
        let drives = self.shared_drives(&spec, role).await;
        borrowed::destination(&spec, role, &*self.config, &drives).map_err(CoreError::Refused)?;
        allowlist::check(&spec, role).map_err(CoreError::Refused)?;
        for key in ["YT_DLP_OPTIONS", "RCLONE_FLAGS"] {
            if let Some(value) = settings.own(key).then(|| settings.get(key)).flatten() {
                allowlist::setting(key, &value, role).map_err(CoreError::Refused)?;
            }
        }
        allowlist::ffmpeg(&mut spec, role, &*settings, &*self.config).map_err(CoreError::Refused)?;
        let part_limit = match self.uploaders.uploader(&spec) {
            Ok(uploader) => {
                let job = UploadJob::new(&spec, role, FileSet::default(), String::new(), false);
                let settings = Some(Arc::clone(&settings) as _);
                let stored = Lookup { store: Arc::clone(&self.tasks.store), owner: spec.owner, settings };
                uploader.preflight(&job, &stored).await.map_err(CoreError::Upload)?;
                uploader.part_limit(&job)
            }
            Err(_) => BOT_PART_LIMIT,
        };
        let now = Instant::now();
        let limits = |load| self.gates.limits(&spec, role, &*settings, load, now);
        let daily = &self.tasks.daily;
        if stored.is_none() {
            daily.task(spec.owner, role, &*settings).await.map_err(CoreError::Refused)?;
        }
        let telegram = self.auth.telegram_id(spec.owner).await?;
        let (paid, sent) = stored.map(|task| (task.paid, task.sent.clone())).unwrap_or_default();
        let terms = Terms { role, telegram, part_limit, paid, sent };
        let added = self.tasks.add(&self.executor, spec.clone(), Arc::clone(&settings) as _, terms, limits);
        if added.is_err() && stored.is_none() {
            daily.undo(spec.owner, role, &*settings).await;
        }
        added
    }

    pub async fn cancel(&self, actor: &Actor, chat: Option<ChatRef>, id: TaskId) -> Result<(), CoreError> {
        let owner = self.tasks.owner(id).ok_or(CoreError::NoTask)?;
        self.check(actor, &self.ops.cancel, Some(owner), chat).await?;
        self.tasks.cancel(id);
        Ok(())
    }

    pub async fn cancel_all(&self, actor: &Actor, chat: Option<ChatRef>) -> Result<usize, CoreError> {
        self.check(actor, &self.ops.cancel_all, None, chat).await?;
        let mut cancelled = 0;
        for (id, owner) in self.tasks.owners() {
            if self.auth.check(actor, &self.ops.cancel_all, Some(owner), chat).await.is_ok() {
                self.tasks.cancel(id);
                cancelled += 1;
            }
        }
        Ok(cancelled)
    }

    pub async fn force_start(
        &self,
        actor: &Actor,
        chat: Option<ChatRef>,
        id: TaskId,
        only: Option<Stage>,
    ) -> Result<(), CoreError> {
        let owner = self.tasks.owner(id).ok_or(CoreError::NoTask)?;
        self.check(actor, &self.ops.force_start, Some(owner), chat).await?;
        self.tasks.force_start(id, only);
        Ok(())
    }

    pub fn merge_skip(&self, user: UserId, group: &str, items: u32) {
        self.tasks.lock().merges.skip(user, group, items);
    }

    pub async fn answer(
        &self,
        actor: &Actor,
        chat: Option<ChatRef>,
        prompt: PromptId,
        answer: Answer,
    ) -> Result<(), CoreError> {
        let ended = || CoreError::Answer(AnswerError::Ended);
        if let Some(user) = self.tasks.prompts.user(prompt) {
            if user != actor.user || !matches!(actor.surface, Surface::Telegram | Surface::Web) {
                return Err(ended());
            }
            return Ok(self.tasks.prompts.answer(prompt, answer)?);
        }
        let task = self.tasks.prompts.task(prompt).ok_or_else(ended)?;
        let owner = self.tasks.owner(task).ok_or_else(ended)?;
        self.check(actor, &self.ops.answer, Some(owner), chat).await?;
        if matches!(answer, Answer::Text(_)) && actor.user != owner {
            return Err(ended());
        }
        Ok(self.tasks.prompts.answer(prompt, answer)?)
    }

    pub async fn confirm(&self, actor: &Actor, chat: Option<ChatRef>, card: Prompt) -> Result<bool, CoreError> {
        let asking = self.tasks.prompts.ask_user(actor.user, chat, card);
        let asking = asking.ok_or_else(|| CoreError::Refused(Refusal::new("ai.cards_full", &[])))?;
        Ok(matches!(asking.await, Ok(Answer::Confirmed(true))))
    }

    pub async fn list(&self, actor: &Actor, chat: Option<ChatRef>, all: bool) -> Result<Vec<TaskInfo>, CoreError> {
        self.check(actor, &self.ops.list_tasks, None, chat).await?;
        let table = self.tasks.lock();
        let mut tasks: Vec<_> = table
            .live
            .iter()
            .filter(|(_, live)| all || live.spec.owner == actor.user)
            .map(|(&id, live)| info(id, live))
            .collect();
        tasks.sort_by_key(|t| t.id);
        Ok(tasks)
    }

    #[must_use]
    pub fn task(&self, id: TaskId) -> Option<TaskInfo> {
        self.tasks.lock().live.get(&id).map(|live| info(id, live))
    }

    #[must_use]
    pub fn ended(&self, id: TaskId) -> Option<TaskInfo> {
        self.tasks.lock().ended.iter().rev().find(|t| t.id == id).cloned()
    }

    pub(in crate::core) fn torrent(&self, id: TaskId) -> Option<(Arc<dyn Downloader>, TaskCtx)> {
        let (spec, ctx) = self.tasks.lock().live.get(&id).map(|l| (l.spec.clone(), l.ctx.clone()))?;
        let downloader = self.downloaders.downloader(&spec, &*ctx.settings).ok()?;
        downloader.torrent().is_some().then_some((downloader, ctx))
    }

    pub(in crate::core) fn set_dest(&self, id: TaskId, dest: Destination) -> bool {
        self.tasks.lock().live.get_mut(&id).map(|live| live.spec.dest = dest).is_some()
    }

    #[must_use]
    pub fn events_queued(&self) -> usize {
        self.tasks.events.queued()
    }
}

fn info(id: TaskId, live: &Live) -> TaskInfo {
    let progress = live.ctx.progress.snapshot();
    TaskInfo {
        id,
        owner: live.spec.owner,
        state: live.state,
        origin: live.spec.origin.clone(),
        mode: TaskMode::of(&live.spec.dest),
        engine: live.spec.engine.clone(),
        source: live.spec.source.clone(),
        dest: live.spec.dest.clone(),
        opts: live.spec.opts.clone(),
        name: Some(progress.detail.name.clone())
            .filter(|n| !n.is_empty())
            .or_else(|| live.spec.opts.name.clone())
            .unwrap_or_default(),
        added: live.added,
        progress,
    }
}

fn unresolved(dest: &Destination) -> Option<&'static str> {
    let named = |target: &Option<TgTarget>| matches!(target, Some(TgTarget::Named(_)));
    match dest {
        Destination::Named(_) => Some("-up"),
        Destination::Telegram { chat, .. } if named(chat) => Some("-ud"),
        Destination::Telegram { copy, .. } if named(copy) => Some("-up"),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
