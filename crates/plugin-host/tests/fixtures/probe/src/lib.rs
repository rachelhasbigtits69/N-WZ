//! Test fixture command that exercises one host rule at a time, chosen by its arguments: http, read, run, spin, hog
//! and AI.

use std::time::Duration;

use rmlx_plugin_api::command::{Guest, export_command};
use rmlx_plugin_api::fs::{self, Folder, Mode};
use rmlx_plugin_api::http::Request;
use rmlx_plugin_api::{ai, run};
use rmlx_plugin_api::types::{ButtonPress, Error, Invocation, ProgressSpec, Reply, Response};

struct Probe;

impl Guest for Probe {
    fn invoke(invocation: Invocation) -> Result<Reply, Error> {
        let (what, arg) = invocation.args.split_once(' ').unwrap_or((&invocation.args, ""));
        let text = match what {
            "echo" => arg.to_owned(),
            "http" => Request::get(arg).timeout(Duration::from_secs(2)).send()?.status.to_string(),
            "read" => {
                let file = fs::open(Folder::PluginData, arg, Mode::Read)?;
                let chunk = fs::read(file, 4096)?;
                fs::close(file);
                String::from_utf8_lossy(&chunk).into_owned()
            }
            "run" => {
                let output = run::spawn(arg, &[], &ProgressSpec::None, None)?;
                String::from_utf8_lossy(&output.stdout).into_owned()
            }
            "ai" => ai::complete(arg, None)?,
            "ai-schema" => ai::complete("count", Some(arg))?,
            "spin" => loop {
                std::hint::black_box(());
            },
            "hog" => {
                let mib: usize = arg.parse().map_err(|e| Error::failed("plugin_failed", e))?;
                std::hint::black_box(vec![1u8; mib << 20]).len().to_string()
            }
            _ => return Err(Error::failed("plugin_failed", format!("unknown probe {what:?}"))),
        };
        Ok(Reply { text, buttons: Vec::new(), file: None, photo: None })
    }

    fn press(_: ButtonPress) -> Result<Response, Error> {
        Ok(Response { toast: None, alert: false, actions: Vec::new() })
    }
}

export_command!(Probe);
