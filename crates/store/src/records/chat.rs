//! `Chat`: a stored chat's authorized and dump flags, keyed `<chat>` or `<chat>:<thread>`.

use rmlx_types::ChatRef;
use serde::{Deserialize, Serialize};

use super::Record;
use crate::Collection;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Chat {
    pub chat: ChatRef,
    pub authorized: bool,
    pub dump: bool,
}

impl Chat {
    #[must_use]
    pub fn key_of(chat: ChatRef) -> String {
        match chat.thread {
            Some(thread) => format!("{}:{thread}", chat.chat),
            None => chat.chat.to_string(),
        }
    }
}

impl Record for Chat {
    const COLLECTION: Collection = Collection::Chats;
    fn key(&self) -> String {
        Self::key_of(self.chat)
    }
}
