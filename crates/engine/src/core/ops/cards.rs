//! Confirmation cards, built from validated input and core state, never from the model's words. `Core::card`: a fixed
//! message and exact diff; `Input::target`: what the audit log names.

use rmlx_types::{Actor, ChatRef, OptionValue, Prompt, PromptId, TaskId};

use super::tools::{Input, bad_input, setting_value};
use crate::core::{Core, CoreError};

fn text(value: Option<&OptionValue>) -> String {
    value.map(crate::config::settings::reference::value_text).unwrap_or_else(|| "default".into())
}

impl Input {
    pub(super) fn target(&self) -> String {
        match self {
            Self::Cancel { task } | Self::ForceStart { task, .. } => task.to_string(),
            Self::Answer { prompt, .. } => prompt.to_string(),
            Self::SetUserSetting { key, .. } | Self::SetBotSetting { key, .. } => key.clone(),
            _ => String::new(),
        }
    }
}

impl Core {
    pub(super) async fn card(&self, actor: &Actor, chat: Option<ChatRef>, input: &Input) -> Result<Prompt, CoreError> {
        let (key, diff) = match input {
            Input::ListTasks { .. }
            | Input::Search { .. }
            | Input::GetUserSetting { .. }
            | Input::GetBotSetting { .. } => return Err(bad_input()),
            Input::Submit { link, args } => (
                "ai.card_submit",
                Some(if args.is_empty() { format!("/mirror {link}") } else { format!("/mirror {link} {args}") }),
            ),
            Input::Answer { prompt, picks } => {
                let pending = self.own_choice(actor, PromptId(*prompt))?;
                let diff = match pending {
                    Prompt::Choose { options, .. } => {
                        let [pick] = picks.as_slice() else { return Err(bad_input()) };
                        options.get(*pick).ok_or_else(bad_input)?.clone()
                    }
                    Prompt::SelectFiles(files) => picks
                        .iter()
                        .map(|pick| files.get(*pick).map(|file| file.path.display().to_string()).ok_or_else(bad_input))
                        .collect::<Result<Vec<_>, _>>()?
                        .join("\n"),
                    _ => return Err(bad_input()),
                };
                ("ai.card_answer", Some(diff))
            }
            Input::Cancel { task } => {
                self.own_task(actor, TaskId(*task))?;
                ("ai.card_cancel", Some(self.task_name(*task)?))
            }
            Input::CancelAll => ("ai.card_cancel_all", None),
            Input::ForceStart { task, only } => {
                let mut diff = self.task_name(*task)?;
                if let Some(only) = only {
                    diff.push_str(&format!(" · {only}"));
                }
                ("ai.card_force_start", Some(diff))
            }
            Input::SetUserSetting { key, value } | Input::SetBotSetting { key, value } => {
                let new = setting_value(key, value.clone())?;
                let old = if matches!(input, Input::SetUserSetting { .. }) {
                    self.user_setting(actor, chat, key).await?
                } else {
                    self.bot_setting(actor, chat, key).await?
                };
                ("ai.card_setting", Some(format!("- {key} = {}\n+ {key} = {}", text(old.as_ref()), text(new.as_ref()))))
            }
        };
        Ok(Prompt::Confirm { key: key.into(), diff })
    }

    fn task_name(&self, task: u64) -> Result<String, CoreError> {
        Ok(format!("{} (#{task})", self.task(TaskId(task)).ok_or(CoreError::NoTask)?.name))
    }
}
