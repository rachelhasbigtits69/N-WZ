//! The commands posted in `RSS_CHAT` for feed items, so their tasks belong to the feed. `Posted`: `put` remembers a
//! message's feed, `take` returns it once; the oldest is forgotten.

use std::collections::VecDeque;
use std::sync::{Mutex, PoisonError};

use crate::client::transport::MessageRef;

const KEPT: usize = 256;

#[derive(Debug, Default)]
pub struct Posted(Mutex<VecDeque<(MessageRef, String)>>);

impl Posted {
    pub fn put(&self, at: MessageRef, title: String) {
        let mut posted = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if posted.len() == KEPT {
            posted.pop_front();
        }
        posted.push_back((at, title));
    }

    pub fn take(&self, at: MessageRef) -> Option<String> {
        let mut posted = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let found = posted.iter().position(|(message, _)| *message == at)?;
        posted.remove(found).map(|(_, title)| title)
    }
}
