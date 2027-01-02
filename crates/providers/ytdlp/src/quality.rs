//! The quality menu as a run of `Choose` prompts sharing one timeout. `Menu`, `Act`: buttons and what they do; `main`:
//! the first menu; `ask`: asks until a format is picked, cancel or timeout ending the task.

mod audio;
mod playlist;
mod single;

use std::time::Duration;

use rmlx_types::{Answer, AskError, Prompt, TaskCtx, TaskError};
use serde_json::Value;
use tokio::time::Instant;

pub(crate) use single::Formats;

const TIMEOUT: Duration = Duration::from_secs(120);

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Act {
    Pick(String),
    Rates(usize),
    Mp3,
    Formats,
    Every,
    Levels(String),
    Main,
    Cancel,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Menu {
    pub key: &'static str,
    pub args: Vec<(String, String)>,
    pub buttons: Vec<(String, Act)>,
    pub columns: u8,
    pub footer: u8,
}

impl Menu {
    fn new(key: &'static str, columns: u8) -> Self {
        Self { key, args: Vec::new(), buttons: Vec::new(), columns, footer: 0 }
    }

    fn add(mut self, text: impl Into<String>, act: Act) -> Self {
        self.buttons.push((text.into(), act));
        self
    }

    fn footer(mut self, text: impl Into<String>, act: Act) -> Self {
        self.footer += 1;
        self.add(text, act)
    }

    fn prompt(&self, timeout: Duration) -> Prompt {
        let options = self.buttons.iter().map(|(text, _)| text.clone()).collect();
        Prompt::Choose {
            key: self.key.into(),
            args: self.args.clone(),
            options,
            columns: self.columns,
            footer: self.footer,
            timeout: Some(timeout),
        }
    }
}

pub(crate) fn main(probe: &Value, formats: &Formats) -> Menu {
    if crate::info::is_playlist(probe) { playlist::main() } else { formats.main() }
}

pub(crate) async fn ask(ctx: &TaskCtx, probe: &Value) -> Result<String, TaskError> {
    let deadline = Instant::now() + TIMEOUT;
    let playlist = crate::info::is_playlist(probe);
    let formats = Formats::new(probe);
    let mut menu = main(probe, &formats);
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(AskError::Timeout.into());
        }
        let Answer::Chosen(i) = ctx.ask(menu.prompt(left)).await? else { return Err(AskError::Timeout.into()) };
        let Some((_, act)) = menu.buttons.get(i) else { continue };
        menu = match act.clone() {
            Act::Pick(format) => return Ok(format),
            Act::Rates(group) => formats.rates(group),
            Act::Every => formats.every(),
            Act::Mp3 => audio::mp3(playlist),
            Act::Formats => audio::formats(playlist),
            Act::Levels(format) => audio::levels(playlist, &format),
            Act::Main => main(probe, &formats),
            Act::Cancel => return Err(TaskError::Cancelled),
        };
    }
}

#[cfg(test)]
mod tests;
