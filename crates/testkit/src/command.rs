//! Contract suite for `Command` providers. `command_contract!`: checks command names, button data prefixed with the
//! provider id and within Telegram's limit; `FakeCommand`: echoing fake; `check_flawed`: proves the suite catches
//! breakage.

use async_trait::async_trait;
use rmlx_types::{Action, Button, Command, CommandSpec, Invocation, Press, Provider, Reply, Response, Role, TaskError};

use crate::fake::Flaw;
use crate::{Check, Env};

const MAX_BUTTON_DATA: usize = 64;

#[macro_export]
macro_rules! command_contract {
    ($new:expr, $invocation:expr) => {
        $crate::__contract!(command_contract, command, $new, $invocation;
            names_are_telegram_commands, buttons_carry_its_id, presses_stay_its_own);
    };
}

pub async fn names_are_telegram_commands(c: &dyn Command, _: &Env, _: &Invocation) -> Check {
    let spec = c.spec();
    let mut names: Vec<&str> = spec.aliases.iter().map(String::as_str).chain([spec.name.as_str()]).collect();
    if let Some(bad) = names.iter().find(|n| !is_command(n)) {
        return Err(format!("{bad:?} is not a Telegram command name"));
    }
    names.sort_unstable();
    names.dedup();
    if names.len() != spec.aliases.len() + 1 {
        return Err(format!("{} repeats a name among its aliases", spec.name));
    }
    Ok(())
}

fn is_command(name: &str) -> bool {
    name.len() <= 32
        && name.starts_with(|c: char| c.is_ascii_lowercase())
        && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

pub async fn buttons_carry_its_id(c: &dyn Command, _: &Env, invocation: &Invocation) -> Check {
    let reply = c.run(invocation.clone()).await.map_err(|e| e.to_string())?;
    its_own(c, &reply)
}

fn its_own(c: &dyn Command, reply: &Reply) -> Check {
    for data in reply.buttons.iter().flatten().map(|b| &b.data) {
        if !data.starts_with(c.id()) || data.len() > MAX_BUTTON_DATA {
            return Err(format!("button data {data:?} must start with {:?} and fit {MAX_BUTTON_DATA} bytes", c.id()));
        }
    }
    Ok(())
}

pub async fn presses_stay_its_own(c: &dyn Command, _: &Env, invocation: &Invocation) -> Check {
    let reply = c.run(invocation.clone()).await.map_err(|e| e.to_string())?;
    let Some(button) = reply.buttons.iter().flatten().next() else { return Ok(()) };
    let press = Press { actor: invocation.actor, data: button.data.clone() };
    let response = c.press(press).await.map_err(|e| e.to_string())?;
    response.actions.iter().try_for_each(|action| match action {
        Action::Edit(reply) | Action::Send(reply) => its_own(c, reply),
        Action::Delete => Ok(()),
    })
}

#[derive(Debug, Default)]
pub struct FakeCommand {
    flaw: Flaw,
}

impl Provider for FakeCommand {
    fn id(&self) -> &str {
        "fake-command"
    }
}

#[async_trait]
impl Command for FakeCommand {
    fn spec(&self) -> CommandSpec {
        let name = if self.flaw == Flaw::BadSpec { "Fake-Command" } else { "fake" };
        CommandSpec {
            description: String::new(),
            usage: String::new(),
            name: name.into(),
            aliases: vec![if self.flaw == Flaw::RepeatsAlias { "fake" } else { "f" }.into()],
            role: Role::User,
            pending: None,
            needs_input: false,
            attachment: None,
            ai: false,
        }
    }

    async fn run(&self, invocation: Invocation) -> Result<Reply, TaskError> {
        Ok(self.menu(invocation.args, self.flaw == Flaw::ForeignButton))
    }

    async fn press(&self, press: Press) -> Result<Response, TaskError> {
        let menu = self.menu(press.data, self.flaw == Flaw::ForeignPress);
        Ok(Response { toast: Some("Again".into()), alert: false, actions: vec![Action::Edit(menu)] })
    }
}

impl FakeCommand {
    fn menu(&self, text: String, foreign: bool) -> Reply {
        let prefix = if foreign { "other" } else { self.id() };
        let button = Button { text: "Again".into(), data: format!("{prefix}:again"), url: None };
        Reply { text, buttons: vec![vec![button]], ..Reply::default() }
    }
}

#[cfg(test)]
mod tests {
    use rmlx_types::{Actor, Surface, UserId};

    use super::*;

    async fn check_flawed(flaw: Flaw, rule: impl AsyncFnOnce(&dyn Command, &Env, &Invocation) -> Check) -> String {
        let env = Env::start().await.unwrap();
        let actor = Actor { user: UserId(1), surface: Surface::Telegram };
        let invocation = Invocation { actor, args: "hi".into(), attachment: None };
        rule(&FakeCommand { flaw }, &env, &invocation).await.unwrap_err()
    }

    #[tokio::test]
    async fn the_suite_catches_each_broken_command() {
        assert!(check_flawed(Flaw::BadSpec, names_are_telegram_commands).await.contains("Fake-Command"));
        assert!(check_flawed(Flaw::ForeignButton, buttons_carry_its_id).await.contains("other:again"));
        assert!(check_flawed(Flaw::RepeatsAlias, names_are_telegram_commands).await.contains("repeats"));
        assert!(check_flawed(Flaw::ForeignPress, presses_stay_its_own).await.contains("other:again"));
    }
}
