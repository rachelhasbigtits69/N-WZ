//! AI seams. `Assistant`: `ask` and `explain` for frontends, returning escaped replies; `Complete`: one-shot
//! completions for plugins, charged to the actor's budget; `AiError`: with i18n key.

use async_trait::async_trait;
use thiserror::Error;

use crate::auth::Actor;
use crate::ids::TaskId;
use crate::provider::command::Reply;
use crate::task::spec::Origin;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ask {
    pub text: String,
    pub quoted: Option<String>,
    pub lang: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    pub task: TaskId,
    pub key: String,
    pub args: Vec<(String, String)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum AiError {
    #[error("the AI is off")]
    Off,
    #[error("the AI's daily budget is used up")]
    Budget,
    #[error("the request is too long for the AI")]
    TooLong,
    #[error("the AI failed to answer")]
    Failed,
}

impl AiError {
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::Off => "ai.off",
            Self::Budget => "ai.budget",
            Self::TooLong => "ai.too_long",
            Self::Failed => "ai.failed",
        }
    }
}

#[async_trait]
pub trait Assistant: Send + Sync {
    async fn ask(&self, actor: &Actor, origin: &Origin, ask: Ask) -> Reply;
    async fn explain(&self, actor: &Actor, origin: &Origin, failure: Failure) -> Reply;
}

#[async_trait]
pub trait Complete: Send + Sync {
    async fn complete(&self, actor: &Actor, prompt: &str, schema: Option<&str>) -> Result<String, AiError>;
}
