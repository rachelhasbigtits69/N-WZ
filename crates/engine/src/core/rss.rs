//! RSS scheduler state and target chat. `Rss`: `pause`, `resume`, `start`, `stop`, with a lock over every feed record
//! read-modify-write; `with_rss_fetch`: swaps the fetcher for tests; `rss_on`, `rss_wanted`, `follow_rss`: a changed
//! `DISABLE_RSS` or a newly set `RSS_CHAT` stops or starts the scheduler; `target`, `chat_ref`: what `RSS_CHAT` names.

use std::sync::Arc;

use rmlx_types::{ChatRef, OptionValue, Settings};
use tokio::sync::watch;

use self::fetch::Fetch;
use super::Core;

pub mod feed;
pub mod fetch;
pub mod filter;
pub mod line;
mod monitor;
pub mod ops;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sched {
    Stopped,
    Paused,
    Running,
}

pub(super) struct Rss {
    pub(super) fetch: Arc<dyn Fetch>,
    pub(super) state: watch::Sender<Sched>,
    pub(super) lock: tokio::sync::Mutex<()>,
}

fn on(settings: &dyn Settings) -> bool {
    settings.get("DISABLE_RSS") != Some(OptionValue::Bool(true))
}

impl Rss {
    pub(super) fn new(settings: &dyn Settings) -> Self {
        let state = if on(settings) { Sched::Running } else { Sched::Stopped };
        Self { fetch: Arc::new(fetch::Net), state: watch::Sender::new(state), lock: tokio::sync::Mutex::default() }
    }

    pub(super) fn get(&self) -> Sched {
        *self.state.borrow()
    }

    pub(super) fn pause(&self) {
        self.state.send_if_modified(|s| std::mem::replace(s, Sched::Paused) == Sched::Running);
    }

    pub(super) fn resume(&self) {
        self.state.send_if_modified(|s| *s == Sched::Paused && std::mem::replace(s, Sched::Running) == Sched::Paused);
    }

    pub(super) fn start(&self) -> bool {
        self.state.send_if_modified(|s| std::mem::replace(s, Sched::Running) != Sched::Running)
    }

    pub(super) fn stop(&self) {
        self.state.send_if_modified(|s| std::mem::replace(s, Sched::Stopped) != Sched::Stopped);
    }
}

impl Core {
    #[must_use]
    pub fn with_rss_fetch(mut self, fetch: Arc<dyn Fetch>) -> Self {
        self.rss.fetch = fetch;
        self
    }

    fn rss_on(&self) -> bool {
        on(&*self.config)
    }

    pub(super) fn rss_wanted(&self) -> (bool, bool) {
        (self.rss_on(), target(&*self.config).is_some())
    }

    pub(super) fn follow_rss(&self, (was_on, had_chat): (bool, bool)) {
        let (on, chat) = self.rss_wanted();
        if !on {
            self.rss.stop();
        } else if !was_on || (chat && !had_chat) {
            self.rss.start();
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Id(ChatRef),
    Name(String),
}

#[must_use]
pub fn target(settings: &dyn Settings) -> Option<Target> {
    let text = match settings.get("RSS_CHAT")? {
        OptionValue::Str(text) => text,
        OptionValue::Int(chat) => chat.to_string(),
        _ => return None,
    };
    let number = |part: &str| part.trim().parse::<i64>().ok();
    let (chat, thread) = text.split_once('|').map_or((text.as_str(), None), |(chat, thread)| (chat, number(thread)));
    match number(chat) {
        Some(id) => Some(Target::Id(ChatRef { chat: id, thread })),
        None if chat.trim().is_empty() => None,
        None => Some(Target::Name(chat.trim().to_owned())),
    }
}

fn chat_ref(settings: &dyn Settings) -> Option<Option<ChatRef>> {
    target(settings).map(|target| match target {
        Target::Id(chat) => Some(chat),
        Target::Name(_) => None,
    })
}
