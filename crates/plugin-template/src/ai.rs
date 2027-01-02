//! The mock `ai` import: recorded answers by prompt, refused without the `ai` permission.

use rmlx_plugin_api::host::ai;
use rmlx_plugin_api::host::types::{Error, ErrorKind};
use rmlx_plugin_api::manifest::Permission;

use crate::imports::{State, error};

impl ai::Host for State {
    async fn complete(&mut self, prompt: String, _: Option<String>) -> wasmtime::Result<Result<String, Error>> {
        if !self.permissions.contains(&Permission::Ai) {
            return Ok(Err(error(ErrorKind::Refused, "plugin_refused", "ai is not in the manifest")));
        }
        self.fakes.prompts.push(prompt.clone());
        Ok(match self.fakes.completions.get(&prompt) {
            Some(answer) => Ok(answer.clone()),
            None => Err(error(ErrorKind::Failed, "ai.failed", format!("no recorded answer for the prompt {prompt:?}"))),
        })
    }
}
