//! Test fixture command for `kv` and `log`: sets sized values, gets their length and logs many lines.

use rmlx_plugin_api::command::{Guest, export_command};
use rmlx_plugin_api::kv;
use rmlx_plugin_api::log::{self, Level};
use rmlx_plugin_api::types::{ButtonPress, Error, Invocation, Reply, Response};

struct Store;

fn number(word: &str) -> Result<usize, Error> {
    word.parse().map_err(|e| Error::failed("plugin_failed", e))
}

impl Guest for Store {
    fn invoke(invocation: Invocation) -> Result<Reply, Error> {
        let words: Vec<&str> = invocation.args.split_whitespace().collect();
        let text = match words.as_slice() {
            ["set", key, bytes] => {
                kv::set(key, &"x".repeat(number(bytes)?))?;
                "ok".to_owned()
            }
            ["get", key] => kv::get(key)?.map_or_else(|| "none".to_owned(), |value| value.len().to_string()),
            ["log", lines] => {
                for line in 0..number(lines)? {
                    log::log(Level::Info, &line.to_string());
                }
                "ok".to_owned()
            }
            _ => return Err(Error::failed("plugin_failed", format!("unknown {:?}", invocation.args))),
        };
        Ok(Reply { text, buttons: Vec::new(), file: None, photo: None })
    }

    fn press(_: ButtonPress) -> Result<Response, Error> {
        Ok(Response { toast: None, alert: false, actions: Vec::new() })
    }
}

export_command!(Store);
