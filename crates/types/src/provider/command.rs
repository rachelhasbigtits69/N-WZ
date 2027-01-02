//! Commands, built in or plugin. `Command`: `run` replies, `press` handles its buttons; `CommandSpec`, `Invocation`,
//! `Attachment`, `Reply`, `Button`, `Response`. Button data is looked up server-side, never trusted; only the host
//! grants AI output.

use std::path::PathBuf;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use super::{Provider, TaskError};
use crate::auth::Actor;
use crate::schema::Role;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandSpec {
    pub name: String,
    pub aliases: Vec<String>,
    pub role: Role,
    pub pending: Option<String>,
    #[serde(default)]
    pub needs_input: bool,
    pub attachment: Option<AttachmentLimits>,
    #[serde(default)]
    pub ai: bool,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub usage: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttachmentLimits {
    pub whole_up_to: u64,
    pub head: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attachment {
    pub path: PathBuf,
    pub name: String,
    pub size: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Invocation {
    pub actor: Actor,
    pub args: String,
    pub attachment: Option<Attachment>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Button {
    pub text: String,
    pub data: String,
    #[serde(default)]
    pub url: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reply {
    pub text: String,
    pub buttons: Vec<Vec<Button>>,
    pub file: Option<PathBuf>,
    pub photo: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Press {
    pub actor: Actor,
    pub data: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Edit(Reply),
    Send(Reply),
    Delete,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Response {
    pub toast: Option<String>,
    pub alert: bool,
    pub actions: Vec<Action>,
}

#[async_trait]
pub trait Command: Provider {
    fn spec(&self) -> CommandSpec;
    async fn run(&self, invocation: Invocation) -> Result<Reply, TaskError>;
    async fn press(&self, press: Press) -> Result<Response, TaskError>;
}
