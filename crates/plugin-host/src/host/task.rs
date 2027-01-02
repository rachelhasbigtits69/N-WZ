//! The `task` import for plugins working on a task. `progress`: reports bytes; `ask`: puts a question to the user;
//! `cancelled`: whether the task was cancelled, which a resolver learns in time to clean up.

use rmlx_plugin_api::host::task;
use rmlx_plugin_api::host::types::{Error, ErrorKind};
use rmlx_types::{Answer, AskError, Prompt};

use super::{State, cancelled, error, failed, refused};

impl task::Host for State {
    async fn progress(&mut self, done: u64, total: Option<u64>) -> wasmtime::Result<()> {
        if let Some(ctx) = &self.task {
            if let Some(total) = total {
                ctx.progress.set_total(total);
            }
            ctx.progress.set_done(done);
        }
        Ok(())
    }

    async fn ask(&mut self, key: String, options: Vec<String>) -> wasmtime::Result<Result<u32, Error>> {
        let Some(ctx) = &self.task else { return Ok(Err(refused("ask needs a task"))) };
        let count = options.len();
        Ok(match ctx.ask(Prompt::choose(key.clone(), options)).await {
            Ok(Answer::Chosen(i)) if i < count => Ok(u32::try_from(i).unwrap_or(u32::MAX)),
            Ok(other) => Err(failed(format!("{key}: {other:?} answers none of {count} options"))),
            Err(AskError::Timeout) => Err(error(ErrorKind::Timeout, "prompt.timeout", format!("{key}: no answer"))),
            Err(AskError::Cancelled) => Err(cancelled()),
        })
    }

    async fn cancelled(&mut self) -> wasmtime::Result<bool> {
        Ok(self.task.as_ref().is_some_and(|ctx| ctx.cancel.is_cancelled()))
    }
}
