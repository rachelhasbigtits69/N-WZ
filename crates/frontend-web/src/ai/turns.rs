//! Background AI turns, one at a time per user. `Turns`: each user's current turn; `start`: runs the assistant,
//! refusing while one is running or waiting on a card; `watch`: the caller's own turn status only; `Status`: running,
//! confirm or done; `card_text`: a card's English text.

use std::collections::HashMap;
use std::sync::LazyLock;
use std::sync::Mutex;
use std::sync::PoisonError;
use std::sync::atomic::{AtomicU64, Ordering};

use rmlx_engine::config::i18n::I18n;
use rmlx_types::{Actor, Ask, Event, Origin, Prompt, UserId};
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::watch;

use crate::state::Web;

static I18N: LazyLock<I18n> = LazyLock::new(|| I18n::embedded().unwrap_or_default());

fn card_text(key: &str) -> String {
    I18N.text("en", key, &[]).unwrap_or_else(|_| "Confirm?".to_owned())
}

#[derive(Clone)]
pub enum Status {
    Running,
    Confirm { id: u64, text: String, diff: Option<String> },
    Done(String),
}

struct Turn {
    id: u64,
    status: watch::Receiver<Status>,
}

#[derive(Default)]
pub struct Turns {
    live: Mutex<HashMap<UserId, Turn>>,
    next: AtomicU64,
}

impl Turns {
    pub fn start(&self, web: &Web, actor: &Actor, origin: Origin, ask: Ask) -> Option<u64> {
        let assistant = web.assistant.clone()?;
        let mut live = self.live.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(turn) = live.get(&actor.user)
            && !matches!(&*turn.status.borrow(), Status::Done(_))
        {
            return None;
        }
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (tx, status) = watch::channel(Status::Running);
        live.insert(actor.user, Turn { id, status });
        drop(live);
        let user = actor.user;
        let actor = *actor;
        let mut events = web.core.events();
        tokio::spawn(async move {
            let ask = assistant.ask(&actor, &origin, ask);
            tokio::pin!(ask);
            let mut card = None;
            let reply = loop {
                let event = tokio::select! {
                    reply = &mut ask => break reply,
                    event = events.recv() => event,
                };
                match event {
                    Ok(event) => match &*event {
                        Event::UserPrompt { user: who, chat: None, id, prompt: Prompt::Confirm { key, diff } }
                            if *who == user =>
                        {
                            card = Some(id.0);
                            let _ = tx.send(Status::Confirm { id: id.0, text: card_text(key), diff: diff.clone() });
                        }
                        Event::UserPromptEnded { user: who, id } if *who == user && Some(id.0) == card => {
                            let _ = tx.send(Status::Running);
                        }
                        _ => {}
                    },
                    Err(RecvError::Lagged(_)) => {}
                    Err(RecvError::Closed) => break ask.await,
                }
            };
            let _ = tx.send(Status::Done(super::plain(&reply.text)));
        });
        Some(id)
    }

    pub fn watch(&self, user: UserId, id: u64) -> Option<watch::Receiver<Status>> {
        let live = self.live.lock().unwrap_or_else(PoisonError::into_inner);
        live.get(&user).filter(|turn| turn.id == id).map(|turn| turn.status.clone())
    }
}
