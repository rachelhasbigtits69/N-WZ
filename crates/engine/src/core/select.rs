//! `/select`: reopens a running torrent's file selection. `select`: checks and pauses the task; `done_selecting`: ends
//! the prompt; `Paused::choose`: asks and applies, cancelling over a size limit; `task_for`: own task, or any for
//! sudo.

use std::fmt;
use std::sync::Arc;

use rmlx_types::{Actor, Answer, AskError, ChatRef, Downloader, Prompt, Role, State, TaskCtx, TaskId, TaskSpec};

use super::{Core, CoreError};
use crate::access::auth::AuthError;
use crate::access::gates::{Refusal, check_size, check_storage, size_keys};

pub struct Paused {
    downloader: Arc<dyn Downloader>,
    ctx: TaskCtx,
    spec: TaskSpec,
    role: Role,
}

impl fmt::Debug for Paused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Paused").field("task", &self.ctx.id).finish_non_exhaustive()
    }
}

pub(super) fn refused(key: &'static str) -> CoreError {
    CoreError::Refused(Refusal::new(key, &[]))
}

impl Core {
    pub(super) async fn task_for(
        &self,
        actor: &Actor,
        chat: Option<ChatRef>,
        id: TaskId,
    ) -> Result<(TaskSpec, Role, State), CoreError> {
        let owner = self.tasks.lock().live.get(&id).map(|l| l.spec.owner).ok_or(CoreError::NoTask)?;
        self.check(actor, &self.ops.submit, Some(owner), chat).await.map_err(|e| match e {
            CoreError::Auth(AuthError::Needs(_) | AuthError::Protected) => refused("tg_select.not_yours"),
            e => e,
        })?;
        let table = self.tasks.lock();
        let live = table.live.get(&id).ok_or(CoreError::NoTask)?;
        Ok((live.spec.clone(), live.role, live.state))
    }

    pub async fn select(&self, actor: &Actor, chat: Option<ChatRef>, id: TaskId) -> Result<Paused, CoreError> {
        let (spec, role, state) = self.task_for(actor, chat, id).await?;
        if !matches!(state, State::QueuedDownload | State::Downloading) {
            return Err(refused("tg_select.finished"));
        }
        let (downloader, ctx) = self.torrent(id).ok_or_else(|| refused("tg_select.not_torrent"))?;
        let control = downloader.torrent().ok_or_else(|| refused("tg_select.not_torrent"))?;
        if control.files(&ctx).await.unwrap_or_default().is_empty() {
            return Err(refused("tg_select.metadata"));
        }
        control.pause(&ctx).await.map_err(|_| refused("tg_select.not_torrent"))?;
        Ok(Paused { downloader, ctx, spec: self.tasks.gated(id, &spec), role })
    }
}

impl Core {
    pub async fn done_selecting(&self, actor: &Actor, chat: Option<ChatRef>, id: TaskId) -> Result<(), CoreError> {
        let owner = self.tasks.lock().live.get(&id).map(|l| l.spec.owner).ok_or(CoreError::NoTask)?;
        self.check(actor, &self.ops.cancel, Some(owner), chat).await?;
        Ok(self.tasks.prompts.end_selection(id)?)
    }
}

impl Paused {
    pub async fn choose(self) -> Result<bool, CoreError> {
        let Some(control) = self.downloader.torrent() else { return Ok(false) };
        let files = control.files(&self.ctx).await.unwrap_or_default();
        let picked = match self.ctx.ask(Prompt::SelectFiles(files)).await {
            Ok(Answer::Selected(picked)) => picked,
            Err(AskError::Cancelled) => return Ok(false),
            _ => return control.resume(&self.ctx).await.map(|()| true).map_err(CoreError::Upload),
        };
        if let Err(error) = control.select(&self.ctx, &picked).await {
            control.resume(&self.ctx).await.ok();
            return Err(CoreError::Upload(error));
        }
        if let Err(refusal) = self.limits().await {
            self.ctx.cancel.cancel();
            return Err(CoreError::Refused(refusal));
        }
        control.resume(&self.ctx).await.map(|()| true).map_err(CoreError::Upload)
    }

    async fn limits(&self) -> Result<(), Refusal> {
        let settings = &*self.ctx.settings;
        let size = self.ctx.progress.snapshot().total;
        check_size(settings, self.role, &size_keys(&self.spec, settings), size)?;
        let folder = self.ctx.folder.clone();
        let free = move || crate::stats::disk(&folder).map_or(u64::MAX, |(free, ..)| free);
        let free = tokio::task::spawn_blocking(free).await.unwrap_or(u64::MAX);
        let archive = self.spec.opts.extract.is_some() || self.spec.opts.compress.is_some();
        check_storage(settings, self.role, size, free, archive)
    }
}
