//! The fixed table of operations offered as tools; no roles, sessions, shell, restarts or owner storage. `schema`,
//! `parse`: strict input check; `open_key`, `readable_bot_key`: tools never name secret keys; `own_task`,
//! `own_choice`: the caller's own only; `run_tool`: runs it and returns a view without secrets.

use rmlx_types::{
    Actor, Answer, ChatRef, OpSpec, OptionValue, Origin, Prompt, PromptId, Query, QueryMode, SearchKind, Sensitivity,
    SettingSpec, TaskId, TaskSpec, TokenScope,
};
use serde::Deserialize;
use serde_json::{Value, json};

use super::refused;
use crate::access::gates::Refusal;
use crate::args::{self, task::BadFlag};
use crate::core::settings::setting;
use crate::core::tasks::TaskInfo;
use crate::core::{Core, CoreError};
use crate::runtime::prompts::AnswerError;
use crate::runtime::queue::Stage;

pub(super) struct Tool {
    pub(super) name: &'static str,
    pub(super) scope: TokenScope,
    pub(super) description: &'static str,
}

const fn tool(name: &'static str, scope: TokenScope, description: &'static str) -> Tool {
    Tool { name, scope, description }
}

pub(super) const TOOLS: &[Tool] = &[
    tool("answer", TokenScope::Tasks, "Answer a pending choice or file selection of one of the user's own tasks."),
    tool("cancel", TokenScope::Tasks, "Cancel one of the user's own tasks."),
    tool("cancel_all", TokenScope::Admin, "Cancel every task the user may cancel."),
    tool(
        "force_start",
        TokenScope::Admin,
        "Start a queued task now, skipping the queue; optionally only its download or its upload.",
    ),
    tool("get_bot_setting", TokenScope::Admin, "Read one of the bot's operational settings."),
    tool("get_user_setting", TokenScope::Read, "Read one of the user's own settings."),
    tool(
        "list_tasks",
        TokenScope::Read,
        "List the user's tasks with their state and progress; with all, every user's tasks.",
    ),
    tool("search", TokenScope::Read, "Search the torrent sites for a name; returns names, links, sizes and seeders."),
    tool("set_bot_setting", TokenScope::Admin, "Change one of the bot's settings the user may edit."),
    tool("set_user_setting", TokenScope::Settings, "Change one of the user's own settings."),
    tool(
        "submit",
        TokenScope::Tasks,
        "Start a task: a link and the /mirror flag string, such as `-z` to zip or `-doc` to leech as documents.",
    ),
];

#[derive(Debug)]
pub(super) enum Input {
    ListTasks { all: bool },
    Search { query: String },
    GetUserSetting { key: String },
    GetBotSetting { key: String },
    Submit { link: String, args: String },
    Answer { prompt: u64, picks: Vec<usize> },
    Cancel { task: u64 },
    CancelAll,
    ForceStart { task: u64, only: Option<String> },
    SetUserSetting { key: String, value: Option<String> },
    SetBotSetting { key: String, value: Option<String> },
}

pub(super) fn bad_input() -> CoreError {
    refused("ai.bad_input")
}

pub(super) fn schema(name: &str, op: &OpSpec) -> Option<Value> {
    match name {
        "answer" => Some(json!({
            "type": "object",
            "properties": {
                "prompt": { "type": "integer", "description": "The pending prompt's id." },
                "picks": {
                    "type": "array",
                    "items": { "type": "integer" },
                    "description": "For a choice, the one option's index; for a file selection, the indexes of the files to keep."
                }
            },
            "required": ["prompt", "picks"],
            "additionalProperties": false
        })),
        "set_user_setting" | "set_bot_setting" => Some(json!({
            "type": "object",
            "properties": {
                "key": { "type": "string", "description": "The setting's key, such as AS_DOCUMENT." },
                "value": {
                    "type": "string",
                    "description": "The new value as typed in the settings menu; leave it out to go back to the default."
                }
            },
            "required": ["key"],
            "additionalProperties": false
        })),
        "list_tasks" | "search" | "get_user_setting" | "get_bot_setting" | "submit" | "cancel" | "cancel_all"
        | "force_start" => rmlx_types::json(&op.input).ok(),
        _ => None,
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ListTasksIn {
    #[serde(default)]
    all: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SearchIn {
    #[serde(default)]
    query: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GetSettingIn {
    key: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SubmitIn {
    link: String,
    #[serde(default)]
    args: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AnswerIn {
    prompt: u64,
    picks: Vec<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CancelIn {
    task: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CancelAllIn {}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ForceStartIn {
    task: u64,
    #[serde(default)]
    only: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SetSettingIn {
    key: String,
    #[serde(default)]
    value: Option<String>,
}

pub(super) fn parse(name: &str, input: Value) -> Result<Input, CoreError> {
    if name == "cancel_all" && input.is_null() {
        return Ok(Input::CancelAll);
    }
    let bad = |_| bad_input();
    Ok(match name {
        "list_tasks" => Input::ListTasks { all: serde_json::from_value::<ListTasksIn>(input).map_err(bad)?.all },
        "search" => Input::Search { query: serde_json::from_value::<SearchIn>(input).map_err(bad)?.query },
        "get_user_setting" | "get_bot_setting" => {
            let key = serde_json::from_value::<GetSettingIn>(input).map_err(bad)?.key;
            if name == "get_user_setting" { Input::GetUserSetting { key } } else { Input::GetBotSetting { key } }
        }
        "submit" => {
            let parsed = serde_json::from_value::<SubmitIn>(input).map_err(bad)?;
            Input::Submit { link: parsed.link, args: parsed.args }
        }
        "answer" => {
            let parsed = serde_json::from_value::<AnswerIn>(input).map_err(bad)?;
            Input::Answer { prompt: parsed.prompt, picks: parsed.picks }
        }
        "cancel" => Input::Cancel { task: serde_json::from_value::<CancelIn>(input).map_err(bad)?.task },
        "cancel_all" => {
            serde_json::from_value::<CancelAllIn>(input).map_err(bad)?;
            Input::CancelAll
        }
        "force_start" => {
            let parsed = serde_json::from_value::<ForceStartIn>(input).map_err(bad)?;
            if let Some(only) = parsed.only.as_deref()
                && only != "download"
                && only != "upload"
            {
                return Err(bad_input());
            }
            Input::ForceStart { task: parsed.task, only: parsed.only }
        }
        "set_user_setting" | "set_bot_setting" => {
            let parsed = serde_json::from_value::<SetSettingIn>(input).map_err(bad)?;
            if name == "set_user_setting" {
                Input::SetUserSetting { key: parsed.key, value: parsed.value }
            } else {
                Input::SetBotSetting { key: parsed.key, value: parsed.value }
            }
        }
        _ => return Err(bad_input()),
    })
}

fn open_key(key: &str) -> Result<SettingSpec, CoreError> {
    let spec = setting(key)?;
    if spec.secret {
        return Err(refused("ai.secret_key"));
    }
    Ok(spec)
}

fn readable_bot_key(key: &str) -> Result<SettingSpec, CoreError> {
    let spec = open_key(key)?;
    if spec.sensitivity != Sensitivity::Sudo {
        return Err(refused("ai.secret_key"));
    }
    Ok(spec)
}

pub(super) fn setting_value(key: &str, value: Option<String>) -> Result<Option<OptionValue>, CoreError> {
    let spec = open_key(key)?;
    value.map(|text| crate::config::settings::parse(&spec.kind, &text, key).map_err(|_| bad_input())).transpose()
}

impl Core {
    pub(super) fn own_task(&self, actor: &Actor, task: TaskId) -> Result<(), CoreError> {
        match self.tasks.owner(task) {
            None => Err(CoreError::NoTask),
            Some(owner) if owner != actor.user => Err(refused("ai.not_yours")),
            Some(_) => Ok(()),
        }
    }

    pub(super) fn own_choice(&self, actor: &Actor, prompt: PromptId) -> Result<Prompt, CoreError> {
        let ended = || CoreError::Answer(AnswerError::Ended);
        let (task, pending) = self.tasks.prompts.pending_prompt(prompt).ok_or_else(ended)?;
        if self.tasks.owner(task) != Some(actor.user) {
            return Err(ended());
        }
        match pending {
            Prompt::Choose { .. } | Prompt::SelectFiles(_) => Ok(pending),
            _ => Err(refused("ai.not_yours")),
        }
    }

    pub(super) async fn run_tool(
        &self,
        actor: &Actor,
        chat: Option<ChatRef>,
        origin: &Origin,
        input: Input,
    ) -> Result<Value, CoreError> {
        match input {
            Input::ListTasks { all } => {
                let tasks = self.list(actor, chat, all).await?;
                Ok(json!(tasks.iter().map(TaskInfo::json).collect::<Vec<_>>()))
            }
            Input::Search { query } => {
                let hits = self
                    .search(
                        actor,
                        chat,
                        None,
                        Query {
                            text: query,
                            kind: SearchKind::Torrent,
                            site: None,
                            limit: 10,
                            mode: QueryMode::default(),
                        },
                    )
                    .await?;
                Ok(json!(
                    hits.iter()
                        .map(|hit| json!({
                            "name": hit.name,
                            "link": hit.link,
                            "size": hit.size,
                            "seeders": hit.seeders,
                            "leechers": hit.leechers,
                        }))
                        .collect::<Vec<_>>()
                ))
            }
            Input::GetUserSetting { key } => {
                open_key(&key)?;
                let value = self.user_setting(actor, chat, &key).await?;
                Ok(json!({ "key": key, "value": value }))
            }
            Input::GetBotSetting { key } => {
                readable_bot_key(&key)?;
                let value = self.bot_setting(actor, chat, &key).await?;
                Ok(json!({ "key": key, "value": value }))
            }
            Input::Submit { link, args } => {
                let parsed = args::parse(&args);
                let mapped = parsed.task(false).map_err(|_| CoreError::Refused(Refusal::new(BadFlag::KEY, &[])))?;
                let link = if link.is_empty() { parsed.link } else { link };
                let source = args::link::classify(&link).ok_or_else(|| refused("web_api.bad_link"))?;
                let (up, category) = (parsed.flags.contains_key("-up"), mapped.opts.category.as_deref());
                let dest = self.mirror_dest(actor.user, mapped.dest, up, category).await?;
                let spec = TaskSpec {
                    owner: actor.user,
                    origin: origin.clone(),
                    source,
                    engine: mapped.engine,
                    opts: mapped.opts,
                    dest,
                };
                let id = Box::pin(self.submit(actor, chat, spec)).await?;
                Ok(json!({ "id": id.0 }))
            }
            Input::Answer { prompt, picks } => {
                let pending = self.own_choice(actor, PromptId(prompt))?;
                let answer = match pending {
                    Prompt::Choose { .. } => match picks.as_slice() {
                        [pick] => Answer::Chosen(*pick),
                        _ => return Err(bad_input()),
                    },
                    Prompt::SelectFiles(_) => Answer::Selected(picks),
                    _ => return Err(bad_input()),
                };
                self.answer(actor, chat, PromptId(prompt), answer).await?;
                Ok(json!({ "answered": true }))
            }
            Input::Cancel { task } => {
                self.own_task(actor, TaskId(task))?;
                self.cancel(actor, chat, TaskId(task)).await?;
                Ok(json!({ "cancelled": task }))
            }
            Input::CancelAll => {
                let cancelled = self.cancel_all(actor, chat).await?;
                Ok(json!({ "cancelled": cancelled }))
            }
            Input::ForceStart { task, only } => {
                let only = match only.as_deref() {
                    Some("download") => Some(Stage::Download),
                    Some("upload") => Some(Stage::Upload),
                    _ => None,
                };
                self.force_start(actor, chat, TaskId(task), only).await?;
                Ok(json!({ "started": task }))
            }
            Input::SetUserSetting { key, value } => {
                let value = setting_value(&key, value)?;
                self.set_user_setting(actor, chat, &key, value).await?;
                Ok(json!({ "key": key, "set": true }))
            }
            Input::SetBotSetting { key, value } => {
                let value = setting_value(&key, value)?;
                self.set_bot_setting(actor, chat, &key, value).await?;
                Ok(json!({ "key": key, "set": true }))
            }
        }
    }
}
