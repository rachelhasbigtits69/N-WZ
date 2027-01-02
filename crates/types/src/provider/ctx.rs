//! What a provider or step gets while working on a task. `TaskCtx`: folder, progress, cancel, settings, stored files,
//! `ask`; `Settings`: layered lookup, `own_value` never falls back to the bot's; `Sessions`: the owner's session;
//! `TaskError`: i18n key for users, detail for logs.

use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;

use async_trait::async_trait;
use thiserror::Error;
use tokio_util::sync::CancellationToken;

use crate::ids::{TaskId, UserId};
use crate::provider::media::{Prober, Thumbnailer};
use crate::provider::prompt::{Answer, AskError, Asker, Prompt};
use crate::provider::stored::TaskFiles;
use crate::provider::upload::Link;
use crate::secret::Secret;
use crate::task::leech::Leech;
use crate::task::options::OptionValue;
use crate::task::progress::Progress;
use crate::task::spec::TaskSpec;

pub trait Settings: Send + Sync {
    fn get(&self, key: &str) -> Option<OptionValue>;

    fn own_value(&self, _key: &str) -> Option<OptionValue> {
        None
    }
}

pub fn excepted(settings: &dyn Settings, chat: i64) -> bool {
    matches!(settings.get("EXCEP_CHATS"), Some(OptionValue::List(chats)) if chats.contains(&OptionValue::Int(chat)))
}

#[derive(Clone, Copy)]
pub struct TaskView<'a> {
    pub spec: &'a TaskSpec,
    pub settings: &'a dyn Settings,
}

#[derive(Clone)]
pub struct TaskCtx {
    pub id: TaskId,
    pub progress: Arc<Progress>,
    pub cancel: CancellationToken,
    pub folder: PathBuf,
    pub settings: Arc<dyn Settings>,
    pub asker: Arc<dyn Asker>,
    pub files: Arc<dyn TaskFiles>,
    pub leech: Option<Leech>,
    pub media: Option<Arc<dyn Thumbnailer>>,
    pub prober: Option<Arc<dyn Prober>>,
    pub sessions: Option<Arc<dyn Sessions>>,
}

#[async_trait]
pub trait Sessions: Send + Sync {
    async fn open(&self, user: UserId, ctx: &TaskCtx) -> Result<Option<Secret>, TaskError>;
}

impl fmt::Debug for TaskView<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TaskView").field("spec", self.spec).finish_non_exhaustive()
    }
}

impl fmt::Debug for TaskCtx {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TaskCtx").field("id", &self.id).field("folder", &self.folder).finish_non_exhaustive()
    }
}

impl TaskCtx {
    pub async fn ask(&self, prompt: Prompt) -> Result<Answer, AskError> {
        self.cancel.run_until_cancelled(self.asker.ask(self.id, prompt)).await.unwrap_or(Err(AskError::Cancelled))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum TaskError {
    #[error("cancelled")]
    Cancelled,
    #[error("{key}: {detail}")]
    Failed { key: String, args: Vec<(String, String)>, detail: String, links: Vec<Link> },
}

impl TaskError {
    #[must_use]
    pub fn failed(key: impl Into<String>, detail: impl Into<String>) -> Self {
        Self::Failed { key: key.into(), args: Vec::new(), detail: detail.into(), links: Vec::new() }
    }

    #[must_use]
    pub fn with_args(key: impl Into<String>, args: &[(&str, &str)], detail: impl Into<String>) -> Self {
        let args = args.iter().map(|(name, value)| ((*name).to_owned(), (*value).to_owned())).collect();
        Self::Failed { key: key.into(), args, detail: detail.into(), links: Vec::new() }
    }
}

impl From<AskError> for TaskError {
    fn from(error: AskError) -> Self {
        match error {
            AskError::Cancelled => Self::Cancelled,
            AskError::Timeout => Self::failed("prompt.timeout", error.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use async_trait::async_trait;
    use tokio_util::sync::CancellationToken;

    use super::{Settings, TaskCtx};
    use crate::event::Event;
    use crate::ids::TaskId;
    use crate::provider::prompt::{Answer, AskError, Asker, Prompt};
    use crate::task::options::OptionValue;
    use crate::task::progress::Progress;

    struct NoSettings;
    impl Settings for NoSettings {
        fn get(&self, _: &str) -> Option<OptionValue> {
            None
        }
    }

    struct Never;
    #[async_trait]
    impl Asker for Never {
        async fn ask(&self, _: TaskId, _: Prompt) -> Result<Answer, AskError> {
            std::future::pending().await
        }
    }

    fn ctx(cancel: CancellationToken) -> TaskCtx {
        TaskCtx {
            id: TaskId(1),
            progress: Arc::new(Progress::default()),
            cancel,
            folder: "downloads/1".into(),
            settings: Arc::new(NoSettings),
            asker: Arc::new(Never),
            files: Arc::new(crate::NoFiles),
            leech: None,
            media: None,
            prober: None,
            sessions: None,
        }
    }

    #[test]
    fn shared_types_are_send_and_sync() {
        fn check<T: Send + Sync>() {}
        check::<Event>();
        check::<TaskCtx>();
    }

    #[tokio::test]
    async fn a_cancelled_task_ends_its_prompt() {
        let cancel = CancellationToken::new();
        let ctx = ctx(cancel.clone());
        cancel.cancel();
        assert_eq!(ctx.ask(Prompt::choose("q", vec![])).await, Err(AskError::Cancelled));
    }
}
