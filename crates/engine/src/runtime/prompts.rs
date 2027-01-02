//! Questions to the user: `ask` and `answer`. `Prompts`: sends each question as an event and waits for an answer or
//! timeout; `answer`, `end_selection`: end a waiting prompt; `link`, `by_link`: hashed secrets that die with the
//! prompt; `ask_user`: a card, limited per user; `set_files`: replaces selection files. Lock `pending` before the
//! links; dropping the wait forgets the prompt.

use std::collections::HashMap;
use std::fmt;
use std::future::Future;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use async_trait::async_trait;
use rmlx_types::{Answer, AskError, Asker, ChatRef, Event, Prompt, PromptFile, PromptId, TaskId, UserId};
use thiserror::Error;
use tokio::sync::oneshot;

use crate::access::secret::{self, NoRandom};
use crate::runtime::events::Events;

pub const MAX_CARDS: usize = 3;
const PASSPHRASE_WAIT: Duration = Duration::from_secs(120);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum AnswerError {
    #[error("no such prompt, or it has ended")]
    Ended,
    #[error("the answer doesn't fit the prompt")]
    Invalid,
}

impl AnswerError {
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::Ended => "prompt.ended",
            Self::Invalid => "prompt.invalid",
        }
    }
}

#[derive(Clone, Copy)]
enum Owner {
    Task(TaskId),
    User(UserId),
}

struct Pending {
    owner: Owner,
    prompt: Prompt,
    reply: oneshot::Sender<Answer>,
}

pub struct Prompts {
    events: Arc<Events>,
    timeout: Duration,
    next: AtomicU64,
    pending: Mutex<HashMap<PromptId, Pending>>,
    links: Mutex<HashMap<String, (PromptId, UserId)>>,
}

impl fmt::Debug for Prompts {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Prompts").field("timeout", &self.timeout).finish_non_exhaustive()
    }
}

impl Prompts {
    #[must_use]
    pub fn new(events: Arc<Events>, timeout: Duration) -> Self {
        Self { events, timeout, next: AtomicU64::new(1), pending: Mutex::default(), links: Mutex::default() }
    }

    fn pending(&self) -> MutexGuard<'_, HashMap<PromptId, Pending>> {
        self.pending.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn links(&self) -> MutexGuard<'_, HashMap<String, (PromptId, UserId)>> {
        self.links.lock().unwrap_or_else(PoisonError::into_inner)
    }

    #[must_use]
    pub fn task(&self, id: PromptId) -> Option<TaskId> {
        match self.pending().get(&id)?.owner {
            Owner::Task(task) => Some(task),
            Owner::User(_) => None,
        }
    }

    #[must_use]
    pub fn pending_prompt(&self, id: PromptId) -> Option<(TaskId, Prompt)> {
        let pending = self.pending();
        let entry = pending.get(&id)?;
        match entry.owner {
            Owner::Task(task) => Some((task, entry.prompt.clone())),
            Owner::User(_) => None,
        }
    }

    #[must_use]
    pub fn choices(&self, tasks: &[TaskId]) -> Vec<(PromptId, TaskId, Prompt)> {
        let mut found: Vec<_> = self
            .pending()
            .iter()
            .filter_map(|(&id, entry)| match (entry.owner, &entry.prompt) {
                (Owner::Task(task), Prompt::Choose { .. } | Prompt::SelectFiles(_)) if tasks.contains(&task) => {
                    Some((id, task, entry.prompt.clone()))
                }
                _ => None,
            })
            .collect();
        found.sort_by_key(|(id, ..)| id.0);
        found
    }

    #[must_use]
    pub fn user(&self, id: PromptId) -> Option<UserId> {
        match self.pending().get(&id)?.owner {
            Owner::User(user) => Some(user),
            Owner::Task(_) => None,
        }
    }

    pub fn answer(&self, id: PromptId, answer: Answer) -> Result<(), AnswerError> {
        let mut pending = self.pending();
        let prompt = &pending.get(&id).ok_or(AnswerError::Ended)?.prompt;
        if !fits(prompt, &answer) {
            return Err(AnswerError::Invalid);
        }
        let entry = pending.remove(&id).ok_or(AnswerError::Ended)?;
        entry.reply.send(answer).map_err(|_| AnswerError::Ended)
    }

    pub fn end_selection(&self, task: TaskId) -> Result<(), AnswerError> {
        let mut pending = self.pending();
        let id = pending
            .iter()
            .filter_map(|(&id, p)| {
                (matches!(p.owner, Owner::Task(owned) if owned == task) && matches!(p.prompt, Prompt::SelectFiles(_)))
                    .then_some(id)
            })
            .max()
            .ok_or(AnswerError::Ended)?;
        let entry = pending.remove(&id).ok_or(AnswerError::Ended)?;
        entry.reply.send(Answer::Confirmed(true)).map_err(|_| AnswerError::Ended)
    }

    pub fn link(&self, id: PromptId, user: UserId) -> Result<Option<String>, NoRandom> {
        let link = secret::token(16)?;
        let pending = self.pending();
        if !pending.contains_key(&id) {
            return Ok(None);
        }
        let mut links = self.links();
        links.retain(|_, (at, who)| *at != id || *who != user);
        links.insert(secret::hash(&link), (id, user));
        Ok(Some(link))
    }

    #[must_use]
    pub fn by_link(&self, secret: &str) -> Option<(PromptId, UserId)> {
        let pending = self.pending();
        let found = self.links().get(&secret::hash(secret)).copied()?;
        pending.contains_key(&found.0).then_some(found)
    }

    pub fn set_files(&self, id: PromptId, files: Vec<PromptFile>) -> bool {
        let mut pending = self.pending();
        match pending.get_mut(&id).map(|p| &mut p.prompt) {
            Some(Prompt::SelectFiles(held)) => {
                *held = files;
                true
            }
            _ => false,
        }
    }

    pub fn ask_user(
        &self,
        user: UserId,
        chat: Option<ChatRef>,
        prompt: Prompt,
    ) -> Option<impl Future<Output = Result<Answer, AskError>> + '_> {
        let id = PromptId(self.next.fetch_add(1, Relaxed));
        let (reply, answer) = oneshot::channel();
        {
            let mut pending = self.pending();
            if pending.values().filter(|p| matches!(p.owner, Owner::User(u) if u == user)).count() >= MAX_CARDS {
                return None;
            }
            pending.insert(id, Pending { owner: Owner::User(user), prompt: prompt.clone(), reply });
        }
        let forget = Forget { prompts: self, owner: Owner::User(user), id };
        self.events.emit(Event::UserPrompt { user, chat, id, prompt });
        Some(async move {
            let _forget = forget;
            match tokio::time::timeout(self.timeout, answer).await {
                Ok(Ok(answer)) => Ok(answer),
                Ok(Err(_)) => Err(AskError::Cancelled),
                Err(_) => Err(AskError::Timeout),
            }
        })
    }

    fn forget(&self, owner: Owner, id: PromptId) {
        self.pending().remove(&id);
        self.links().retain(|_, (at, _)| *at != id);
        match owner {
            Owner::Task(task) => self.events.emit(Event::PromptEnded { task, id }),
            Owner::User(user) => self.events.emit(Event::UserPromptEnded { user, id }),
        }
    }
}

fn fits(prompt: &Prompt, answer: &Answer) -> bool {
    match (prompt, answer) {
        (Prompt::SelectFiles(files), Answer::Selected(picked)) => picked.iter().all(|&i| i < files.len()),
        (Prompt::Choose { options, .. }, Answer::Chosen(i)) => *i < options.len(),
        (Prompt::Confirm { .. }, Answer::Confirmed(_)) | (Prompt::Passphrase { .. }, Answer::Text(_)) => true,
        _ => false,
    }
}

struct Forget<'a> {
    prompts: &'a Prompts,
    owner: Owner,
    id: PromptId,
}

impl Drop for Forget<'_> {
    fn drop(&mut self) {
        self.prompts.forget(self.owner, self.id);
    }
}

#[async_trait]
impl Asker for Prompts {
    async fn ask(&self, task: TaskId, prompt: Prompt) -> Result<Answer, AskError> {
        let id = PromptId(self.next.fetch_add(1, Relaxed));
        let timeout = match &prompt {
            Prompt::SelectFiles(_) => None,
            Prompt::Choose { timeout: Some(timeout), .. } => Some(*timeout),
            Prompt::Passphrase { .. } => Some(PASSPHRASE_WAIT),
            _ => Some(self.timeout),
        };
        let (reply, answer) = oneshot::channel();
        self.pending().insert(id, Pending { owner: Owner::Task(task), prompt: prompt.clone(), reply });
        let _forget = Forget { prompts: self, owner: Owner::Task(task), id };
        self.events.emit(Event::Prompt { task, id, prompt });
        match timeout {
            Some(timeout) => match tokio::time::timeout(timeout, answer).await {
                Ok(Ok(answer)) => Ok(answer),
                Ok(Err(_)) => Err(AskError::Cancelled),
                Err(_) => Err(AskError::Timeout),
            },
            None => answer.await.map_err(|_| AskError::Cancelled),
        }
    }
}

#[cfg(test)]
mod tests;
