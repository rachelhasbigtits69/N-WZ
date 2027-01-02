//! A command plugin's `[[commands]]` as `Command`s, one each, so a press is checked against that command's role.
//! `ours`/`theirs`: swap plugin and command names in button data; `reply`, `response`: convert answers; `attach`:
//! replied file as a read-only handle; `same_file`: refuses a path swapped for another file since the plugin opened
//! it.

use std::fs::File;
use std::sync::Arc;

use async_trait::async_trait;
use rmlx_plugin_api::host::command::CommandPre;
use rmlx_plugin_api::host::fs::{Folder, Mode};
use rmlx_plugin_api::host::types as wit;
use rmlx_plugin_api::manifest::{self, Access};
use rmlx_types::{
    Action, Attachment, AttachmentLimits, Button, Command, CommandSpec, Invocation, Press, Provider, Reply, Response,
    Role, TaskError,
};

use super::convert::answer;
use crate::host::{Files, Open, failed, refused};
use crate::runtime::{Call, Plugin};

#[derive(Debug)]
pub struct PluginCommand {
    plugin: Arc<Plugin>,
    command: manifest::Command,
}

impl PluginCommand {
    #[must_use]
    pub fn all(plugin: &Arc<Plugin>) -> Vec<Self> {
        let commands = plugin.manifest().commands.iter().cloned();
        commands.map(|command| Self { plugin: Arc::clone(plugin), command }).collect()
    }

    fn ours(&self, data: String) -> String {
        swap(data, &self.plugin.manifest().name, &self.command.name)
    }

    fn theirs(&self, data: String) -> String {
        swap(data, &self.command.name, &self.plugin.manifest().name)
    }

    fn reply(&self, files: &mut Files, reply: wit::Reply) -> Result<Reply, wit::Error> {
        let file = reply.file.map(|handle| {
            let open = files.get(handle)?;
            if open.folder != Some(Folder::PluginData) {
                return Err(refused("a reply's file must be in the plugin's data folder"));
            }
            if !same_file(&open.file, &open.path) {
                return Err(refused("a reply's file must still be the one the plugin opened"));
            }
            Ok(open.path.clone())
        });
        let buttons = reply.buttons.into_iter().map(|row| {
            row.into_iter()
                .map(|button| {
                    let data = if button.url.is_none() { self.ours(button.data) } else { button.data };
                    Button { text: button.text, data, url: button.url }
                })
                .collect()
        });
        Ok(Reply { text: reply.text, buttons: buttons.collect(), file: file.transpose()?, photo: reply.photo })
    }

    fn response(&self, files: &mut Files, response: wit::Response) -> Result<Response, wit::Error> {
        let action = |action| {
            Ok(match action {
                wit::Action::Edit(reply) => Action::Edit(self.reply(files, reply)?),
                wit::Action::Send(reply) => Action::Send(self.reply(files, reply)?),
                wit::Action::Delete => Action::Delete,
            })
        };
        let actions = response.actions.into_iter().map(action).collect::<Result<_, wit::Error>>()?;
        Ok(Response { toast: response.toast, alert: response.alert, actions })
    }
}

fn swap(data: String, from: &str, to: &str) -> String {
    match data.strip_prefix(from).and_then(|rest| rest.strip_prefix(':')) {
        Some(rest) => format!("{to}:{rest}"),
        None => data,
    }
}

fn attach(files: &mut Files, attachment: Attachment) -> Result<wit::Attachment, wit::Error> {
    let file = File::open(&attachment.path).map_err(|e| failed(format!("the attachment: {e}")))?;
    let handle = files.insert(Open { file, path: attachment.path, folder: None, mode: Mode::Read });
    Ok(wit::Attachment { file: handle, name: attachment.name, size: attachment.size })
}

fn user(actor: rmlx_types::Actor) -> i64 {
    i64::try_from(actor.user.0).unwrap_or(i64::MAX)
}

impl Provider for PluginCommand {
    fn id(&self) -> &str {
        &self.command.name
    }
}

#[async_trait]
impl Command for PluginCommand {
    fn spec(&self) -> CommandSpec {
        let command = &self.command;
        let role = match command.access {
            Access::Authorized => Role::User,
            Access::Sudo => Role::Sudo,
            Access::Owner => Role::Owner,
        };
        let attachment = command.attachment.map(|a| AttachmentLimits { whole_up_to: a.whole_up_to, head: a.head });
        let (name, aliases, pending) = (command.name.clone(), command.aliases.clone(), command.pending.clone());
        let needs_input = command.usage.split_whitespace().nth(1).is_some();
        let (description, usage) = (command.description.clone(), command.usage.clone());
        CommandSpec { name, aliases, role, pending, needs_input, attachment, ai: self.plugin.ai(), description, usage }
    }

    async fn run(&self, invocation: Invocation) -> Result<Reply, TaskError> {
        let call = Call { actor: Some(invocation.actor), ..Call::default() };
        let call = self.plugin.call(call, |mut store, pre| async move {
            let attachment = invocation.attachment.map(|a| attach(&mut store.data_mut().files, a)).transpose()?;
            let args = invocation.args;
            let invocation =
                wit::Invocation { command: self.command.name.clone(), args, user: user(invocation.actor), attachment };
            let plugin = CommandPre::new(pre)?.instantiate_async(&mut store).await?;
            let reply = plugin.call_invoke(&mut store, &invocation).await?;
            Ok(reply.and_then(|reply| self.reply(&mut store.data_mut().files, reply)))
        });
        answer(call.await)
    }

    async fn press(&self, press: Press) -> Result<Response, TaskError> {
        let call = Call { actor: Some(press.actor), ..Call::default() };
        let press = wit::ButtonPress { data: self.theirs(press.data), user: user(press.actor) };
        let call = self.plugin.call(call, |mut store, pre| async move {
            let plugin = CommandPre::new(pre)?.instantiate_async(&mut store).await?;
            let response = plugin.call_press(&mut store, &press).await?;
            Ok(response.and_then(|response| self.response(&mut store.data_mut().files, response)))
        });
        answer(call.await)
    }
}

fn same_file(file: &File, path: &std::path::Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let (Ok(held), Ok(named)) = (file.metadata(), std::fs::metadata(path)) else { return false };
        held.dev() == named.dev() && held.ino() == named.ino()
    }
    #[cfg(not(unix))]
    {
        let _ = (file, path);
        true
    }
}
