//! Test fixture command that runs a tool through `run` and replies with what it printed.

use rmlx_plugin_api::command::{Guest, export_command};
use rmlx_plugin_api::run::{self, Arg};
use rmlx_plugin_api::types::{ButtonPress, Error, Invocation, ProgressSpec, Reply, Response};

struct Tool;

impl Guest for Tool {
    fn invoke(invocation: Invocation) -> Result<Reply, Error> {
        let mut words = invocation.args.split_whitespace();
        let tool = words.next().unwrap_or_default();
        let args: Vec<Arg> = words.map(|word| Arg::Text(word.into())).collect();
        let output = run::spawn(tool, &args, &ProgressSpec::None, None)?;
        Ok(Reply { text: String::from_utf8_lossy(&output.stdout).into_owned(), buttons: Vec::new(), file: None, photo: None })
    }

    fn press(_: ButtonPress) -> Result<Response, Error> {
        Ok(Response { toast: None, alert: false, actions: Vec::new() })
    }
}

export_command!(Tool);
