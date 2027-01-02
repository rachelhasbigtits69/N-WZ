//! `Event`: everything sent on the core's broadcast channel: task progress and endings, what a task sent before it
//! failed, prompts and cards, seeding results and new RSS items.

use serde::{Deserialize, Serialize};

use crate::ids::{ChatRef, TaskId, UserId};
use crate::provider::prompt::{Prompt, PromptId};
use crate::provider::{Link, Uploaded};
use crate::task::lifecycle::State;
use crate::task::progress::TorrentStats;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Event {
    TaskAdded(TaskId),
    TaskChanged(TaskId),
    Prompt {
        task: TaskId,
        id: PromptId,
        prompt: Prompt,
    },
    PromptEnded {
        task: TaskId,
        id: PromptId,
    },
    UserPrompt {
        user: UserId,
        chat: Option<ChatRef>,
        id: PromptId,
        prompt: Prompt,
    },
    UserPromptEnded {
        user: UserId,
        id: PromptId,
    },
    TaskUploaded {
        task: TaskId,
        uploaded: Uploaded,
        name: String,
        size: u64,
    },
    TaskPartSent {
        task: TaskId,
        uploaded: Uploaded,
        name: String,
        size: u64,
    },
    TaskDone {
        task: TaskId,
        uploaded: Uploaded,
        #[serde(default)]
        seeding_stopped: Option<TorrentStats>,
    },
    TaskCancelled(TaskId),
    TaskFailed {
        task: TaskId,
        key: String,
        args: Vec<(String, String)>,
        #[serde(default)]
        links: Vec<Link>,
        state: State,
    },
    Notice {
        key: String,
    },
    PluginsChanged,
    RssItem {
        feed: String,
        user: UserId,
        command: Option<String>,
        tag: Option<String>,
        title: String,
        link: String,
        size: u64,
    },
}
