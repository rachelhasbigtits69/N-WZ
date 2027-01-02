//! Questions providers ask users. `Prompt`, `Answer`, `AskError`; `Asker`: implemented by the engine; `PromptFile`,
//! `Rename`: file selection and renaming.

use std::path::PathBuf;
use std::time::Duration;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::ids::TaskId;
use crate::secret::Secret;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct PromptId(pub u64);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PromptFile {
    pub path: PathBuf,
    pub size: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rename {
    pub folder: bool,
    pub old: String,
    pub new: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Prompt {
    SelectFiles(Vec<PromptFile>),
    Choose {
        key: String,
        #[serde(default)]
        args: Vec<(String, String)>,
        options: Vec<String>,
        #[serde(default = "two")]
        columns: u8,
        #[serde(default)]
        footer: u8,
        #[serde(default)]
        timeout: Option<Duration>,
    },
    Confirm {
        key: String,
        diff: Option<String>,
    },
    Passphrase {
        key: String,
    },
}

const fn two() -> u8 {
    2
}

impl Prompt {
    #[must_use]
    pub fn choose(key: impl Into<String>, options: Vec<String>) -> Self {
        Self::Choose { key: key.into(), args: Vec::new(), options, columns: two(), footer: 0, timeout: None }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Answer {
    Selected(Vec<usize>),
    Chosen(usize),
    Confirmed(bool),
    Text(Secret),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum AskError {
    #[error("the prompt timed out")]
    Timeout,
    #[error("the task was cancelled")]
    Cancelled,
}

#[async_trait]
pub trait Asker: Send + Sync {
    async fn ask(&self, task: TaskId, prompt: Prompt) -> Result<Answer, AskError>;
}
