//! Test fixture command that echoes its arguments with a button; `foreign` puts another plugin's name on the button.

use rmlx_plugin_api::command::{Guest, export_command};
use rmlx_plugin_api::log::{self, Level};
use rmlx_plugin_api::markup::Text;
use rmlx_plugin_api::types::{Action, Button, ButtonPress, Error, Invocation, Reply, Response};

struct Echo;

fn reply(text: &str, owner: &str) -> Reply {
    let again = Button { text: "Again".into(), data: format!("{owner}:again"), url: None };
    Reply { text: Text::default().bold("echo").push(": ").push(text).into(), buttons: vec![vec![again]], file: None, photo: None }
}

impl Guest for Echo {
    fn invoke(invocation: Invocation) -> Result<Reply, Error> {
        log::log(Level::Info, &invocation.args);
        let owner = if invocation.args == "foreign" { "other" } else { "echo" };
        Ok(reply(&invocation.args, owner))
    }

    fn press(press: ButtonPress) -> Result<Response, Error> {
        Ok(Response { toast: Some(press.data), alert: false, actions: vec![Action::Edit(reply("again", "echo"))] })
    }
}

export_command!(Echo);
