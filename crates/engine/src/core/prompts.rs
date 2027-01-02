//! Prompts for the web file selector. `prompt`: a pending prompt for those who may answer; `prompt_link`,
//! `prompt_by_link`: a hashed link secret, answers still checked; `rename_files`: renames inside the torrent only;
//! `inside`: path safety; `choices`: the caller's own pending choices.

use rmlx_types::{Actor, ChatRef, Prompt, PromptId, Rename, Surface, TaskId};

use super::{Core, CoreError};
use crate::access::gates::Refusal;
use crate::runtime::prompts::AnswerError;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingPrompt {
    pub task: TaskId,
    pub name: String,
    pub prompt: Prompt,
    pub renames: bool,
}

fn inside(path: &str) -> bool {
    !path.is_empty()
        && !path.starts_with(['/', '\\'])
        && !path.contains([':', '\0'])
        && path.split(['/', '\\']).all(|part| part != "." && part != "..")
}

fn ended() -> CoreError {
    CoreError::Answer(AnswerError::Ended)
}

impl Core {
    pub async fn prompt(&self, actor: &Actor, chat: Option<ChatRef>, id: PromptId) -> Result<PendingPrompt, CoreError> {
        let (task, prompt) = self.prompt_for(actor, chat, id).await?;
        let name = self.task(task).map(|t| t.name).unwrap_or_default();
        let renames =
            self.torrent(task).and_then(|(downloader, _)| downloader.torrent().map(|c| c.renames())).unwrap_or(false);
        Ok(PendingPrompt { task, name, prompt, renames })
    }

    pub async fn prompt_link(&self, actor: &Actor, chat: Option<ChatRef>, id: PromptId) -> Result<String, CoreError> {
        self.prompt_for(actor, chat, id).await?;
        self.tasks.prompts.link(id, actor.user)?.ok_or_else(ended)
    }

    #[must_use]
    pub fn prompt_by_link(&self, secret: &str) -> Option<(PromptId, Actor)> {
        let (id, user) = self.tasks.prompts.by_link(secret)?;
        Some((id, Actor { user, surface: Surface::Web }))
    }

    pub async fn rename_files(
        &self,
        actor: &Actor,
        chat: Option<ChatRef>,
        id: PromptId,
        renames: &[Rename],
    ) -> Result<(), CoreError> {
        let task = self.tasks.prompts.task(id).ok_or_else(ended)?;
        let owner = self.tasks.owner(task).ok_or_else(ended)?;
        self.check(actor, self.op("rename_files")?, Some(owner), chat).await?;
        let (_, prompt) = self.tasks.prompts.pending_prompt(id).ok_or_else(ended)?;
        if !matches!(prompt, Prompt::SelectFiles(_)) {
            return Err(ended());
        }
        if renames.iter().any(|r| !inside(&r.old) || !inside(&r.new)) {
            return Err(CoreError::Refused(Refusal::new("prompt.bad_rename", &[])));
        }
        let (downloader, ctx) = self.torrent(task).ok_or_else(ended)?;
        let Some(control) = downloader.torrent() else { return Err(ended()) };
        control.rename(&ctx, renames).await.map_err(CoreError::Upload)?;
        if let Ok(files) = control.files(&ctx).await {
            self.tasks.prompts.set_files(id, files);
        }
        Ok(())
    }

    pub async fn choices(
        &self,
        actor: &Actor,
        chat: Option<ChatRef>,
    ) -> Result<Vec<(PromptId, TaskId, Prompt)>, CoreError> {
        let own: Vec<_> = self.list(actor, chat, false).await?.into_iter().map(|t| t.id).collect();
        Ok(self.tasks.prompts.choices(&own))
    }

    async fn prompt_for(
        &self,
        actor: &Actor,
        chat: Option<ChatRef>,
        id: PromptId,
    ) -> Result<(TaskId, Prompt), CoreError> {
        let task = self.tasks.prompts.task(id).ok_or_else(ended)?;
        let owner = self.tasks.owner(task).ok_or_else(ended)?;
        self.check(actor, &self.ops.answer, Some(owner), chat).await?;
        self.tasks.prompts.pending_prompt(id).ok_or_else(ended)
    }
}
