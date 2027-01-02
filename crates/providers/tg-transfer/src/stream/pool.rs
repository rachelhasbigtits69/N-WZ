//! Seats a stream is read through and the messages they remember. `seats`: stream bots, else helper bots, never user
//! accounts; `shared_ids`: only channels and supergroups share message ids between accounts, so others can't be
//! streamed; `Locations`: cached messages for 30 minutes, 512 at most; `message`, `keep`, `forget`: use it.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use rmlx_telegram::lease::Seat;
use rmlx_telegram::pool::Clients;
use rmlx_types::{MsgRef, StreamError};
use vaegram::Client;
use vaegram::types::{Message, PeerRef};

const LIVE: Duration = Duration::from_secs(1800);
const MOST: usize = 512;

pub(super) fn seats(clients: &Clients) -> Vec<Seat> {
    if clients.stream_bots.is_empty() {
        (0..clients.helper_bots.len()).map(Seat::HelperBot).collect()
    } else {
        (0..clients.stream_bots.len()).map(Seat::StreamBot).collect()
    }
}

fn shared_ids(chat: i64) -> bool {
    chat < -1_000_000_000_000
}

type Found = (Arc<Message>, Instant);

#[derive(Debug, Default)]
pub(super) struct Locations {
    found: Mutex<HashMap<(Seat, MsgRef), Found>>,
}

impl Locations {
    pub(super) async fn message(&self, seat: Seat, client: &Client, at: MsgRef) -> Result<Arc<Message>, StreamError> {
        if !shared_ids(at.chat) {
            return Err(StreamError::Gone);
        }
        if let Some(message) = self.hit((seat, at)) {
            return Ok(message);
        }
        let id = i32::try_from(at.message).map_err(|_| StreamError::Gone)?;
        match client.get_messages(PeerRef::Id(at.chat), &[id]).await {
            Ok(found) => match found.into_iter().next().flatten() {
                Some(message) => Ok(self.keep((seat, at), message)),
                None => {
                    self.forget(at);
                    Err(StreamError::Gone)
                }
            },
            Err(error) => Err(StreamError::Failed(error.to_string())),
        }
    }

    fn hit(&self, key: (Seat, MsgRef)) -> Option<Arc<Message>> {
        let found = self.found.lock().unwrap_or_else(PoisonError::into_inner);
        found.get(&key).filter(|(_, read)| read.elapsed() < LIVE).map(|(message, _)| Arc::clone(message))
    }

    fn keep(&self, key: (Seat, MsgRef), message: Message) -> Arc<Message> {
        let mut found = self.found.lock().unwrap_or_else(PoisonError::into_inner);
        if found.len() >= MOST
            && let Some(oldest) = found.iter().min_by_key(|(_, (_, read))| *read).map(|(key, _)| *key)
        {
            found.remove(&oldest);
        }
        let message = Arc::new(message);
        found.insert(key, (Arc::clone(&message), Instant::now()));
        message
    }

    pub(super) fn forget(&self, at: MsgRef) {
        self.found.lock().unwrap_or_else(PoisonError::into_inner).retain(|(_, gone), _| *gone != at);
    }
}

#[cfg(test)]
mod tests {
    use super::shared_ids;

    #[test]
    fn only_channels_and_supergroups_share_message_ids() {
        assert!(shared_ids(-1_000_000_000_005));
        assert!(!shared_ids(-1_000_000_000_000));
        assert!(!shared_ids(-5));
        assert!(!shared_ids(0));
        assert!(!shared_ids(42));
    }
}
