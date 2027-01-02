//! The `ai` import: one-shot completions for a granted command plugin, run and charged as the calling user.
//! `complete`: no tools, capped prompt and answer; `ai_error`: gives the plugin only an i18n key, never provider key,
//! address or error.

use rmlx_plugin_api::host::ai;
use rmlx_plugin_api::host::types::{Error, ErrorKind};
use rmlx_types::{Actor, AiError, Surface};

use super::{State, error, refused};

const SCHEMA: usize = 8 * 1024;

fn ai_error(e: AiError) -> Error {
    let kind = if e == AiError::TooLong { ErrorKind::TooLarge } else { ErrorKind::Failed };
    error(kind, e.key(), e.to_string())
}

impl ai::Host for State {
    async fn complete(&mut self, prompt: String, schema: Option<String>) -> wasmtime::Result<Result<String, Error>> {
        if !self.plugin.grants.ai() {
            return Ok(Err(refused("the owner did not grant `ai`")));
        }
        let Some(actor) = self.actor else { return Ok(Err(refused("`ai` needs the user who ran the command"))) };
        let Some(complete) = &self.plugin.complete else { return Ok(Err(ai_error(AiError::Off))) };
        if schema.as_ref().is_some_and(|schema| schema.len() > SCHEMA) {
            return Ok(Err(ai_error(AiError::TooLong)));
        }
        let actor = Actor { surface: Surface::Plugin, ..actor };
        let limit = self.plugin.limits.ai;
        let answer = tokio::time::timeout(limit, complete.complete(&actor, &prompt, schema.as_deref())).await;
        Ok(match answer {
            Ok(answer) => answer.map_err(ai_error),
            Err(_) => Err(error(ErrorKind::Timeout, AiError::Failed.key(), format!("the AI took over {limit:?}"))),
        })
    }
}
