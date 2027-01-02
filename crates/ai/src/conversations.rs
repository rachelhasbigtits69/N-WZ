//! In-memory conversations, one per chat and user, so group members never share one. `Conversations::start`: continues
//! unless idle, full or under another provider fingerprint; `keep`: stores it, evicting the least recently used. Once
//! outside text enters, auto-run stays off for that conversation.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use crate::llm::Message;

pub const MESSAGES: usize = 40;
pub const IDLE: Duration = Duration::from_secs(30 * 60);
pub const HELD: usize = 1000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Key {
    pub chat: Option<rmlx_types::ChatRef>,
    pub user: rmlx_types::UserId,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Conversation {
    pub messages: Vec<Message>,
    pub outside: bool,
    pub fingerprint: u64,
}

#[derive(Debug, Default)]
pub struct Conversations {
    held: Mutex<HashMap<Key, (Conversation, tokio::time::Instant)>>,
}

impl Conversations {
    pub fn start(&self, key: Key, fingerprint: u64) -> Conversation {
        let mut held = self.lock();
        let kept = held
            .get(&key)
            .filter(|(conversation, used)| {
                tokio::time::Instant::now().duration_since(*used) < IDLE
                    && conversation.messages.len() < MESSAGES
                    && conversation.fingerprint == fingerprint
            })
            .map(|(conversation, _)| conversation.clone());
        match kept {
            Some(conversation) => conversation,
            None => {
                held.remove(&key);
                Conversation { fingerprint, ..Conversation::default() }
            }
        }
    }

    pub fn keep(&self, key: Key, conversation: Conversation) {
        let mut held = self.lock();
        held.insert(key, (conversation, tokio::time::Instant::now()));
        if held.len() > HELD {
            let oldest = held.iter().min_by_key(|(_, (_, used))| *used).map(|(key, _)| *key);
            if let Some(oldest) = oldest {
                held.remove(&oldest);
            }
        }
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<Key, (Conversation, tokio::time::Instant)>> {
        self.held.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests {
    use super::{Conversation, Conversations, HELD, IDLE, Key, MESSAGES};
    use crate::llm::{Block, Message, Speaker};
    use rmlx_types::{ChatRef, UserId};
    use std::sync::Arc;
    use std::time::Duration;

    fn message() -> Message {
        Message { speaker: Speaker::User, blocks: Arc::from(vec![Block::Text("hi".into())]) }
    }

    fn conversation(messages: usize) -> Conversation {
        Conversation { messages: vec![message(); messages], ..Conversation::default() }
    }

    #[tokio::test(start_paused = true)]
    async fn conversations_end_idle_or_full_and_never_cross_users() {
        let conversations = Conversations::default();
        let key = |user: u64| Key { chat: Some(ChatRef { chat: -100, thread: None }), user: UserId(user) };
        let (user3, user4) = (key(3), key(4));

        conversations.keep(user3, conversation(2));
        assert!(conversations.start(user4, 0).messages.is_empty());
        assert_eq!(conversations.start(user3, 0).messages.len(), 2);

        tokio::time::advance(IDLE - Duration::from_secs(60)).await;
        assert_eq!(conversations.start(user3, 0).messages.len(), 2);

        conversations.keep(user3, conversation(2));
        tokio::time::advance(IDLE + Duration::from_secs(60)).await;
        assert!(conversations.start(user3, 0).messages.is_empty());

        conversations.keep(user3, conversation(MESSAGES));
        assert!(conversations.start(user3, 0).messages.is_empty());

        conversations.keep(user3, conversation(MESSAGES - 1));
        assert_eq!(conversations.start(user3, 0).messages.len(), MESSAGES - 1);

        conversations.keep(user3, Conversation { fingerprint: 1, ..conversation(1) });
        let started = conversations.start(user3, 2);
        assert!(started.messages.is_empty());
        assert_eq!(started.fingerprint, 2);

        for user in 100..100 + HELD as u64 + 1 {
            tokio::time::advance(Duration::from_secs(1)).await;
            conversations.keep(key(user), conversation(1));
        }
        assert!(conversations.start(key(100), 0).messages.is_empty());
        assert_eq!(conversations.start(key(101), 0).messages.len(), 1);
    }
}
