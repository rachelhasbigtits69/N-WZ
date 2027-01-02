//! The `log` import: plugin messages into `tracing`, tagged with the plugin's name, length capped and rate limited.

use rmlx_plugin_api::host::log::{self, Level};

use super::State;

const LINE: usize = 4096;

impl log::Host for State {
    async fn log(&mut self, level: Level, message: String) -> wasmtime::Result<()> {
        let mut end = message.len().min(LINE);
        while !message.is_char_boundary(end) {
            end -= 1;
        }
        self.plugin.log.write(level, &message[..end]);
        Ok(())
    }
}
