//! The key store: each user's derived key, wiped on expiry, purge and replacement. `put`: stores with a lifetime;
//! `open`: decrypts a session, wiping a key that no longer fits.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

use rmlx_types::{Secret, UserId};
use tokio::time::{Instant, sleep_until};

use crate::crypto::sealed::{Key, Record, open_with};

static PUTS: AtomicU64 = AtomicU64::new(0);

struct Entry {
    key: Key,
    expires: Instant,
    put: u64,
}

#[derive(Clone, Default)]
pub(super) struct Keys(Arc<Mutex<HashMap<UserId, Entry>>>);

impl Keys {
    fn lock(&self) -> MutexGuard<'_, HashMap<UserId, Entry>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn put(&self, user: UserId, key: Key, ttl: Duration) {
        let (put, expires) = (PUTS.fetch_add(1, Ordering::Relaxed), Instant::now() + ttl);
        self.lock().insert(user, Entry { key, expires, put });
        let keys = Arc::downgrade(&self.0);
        tokio::spawn(async move {
            sleep_until(expires).await;
            let Some(keys) = Weak::upgrade(&keys) else { return };
            let mut keys = keys.lock().unwrap_or_else(PoisonError::into_inner);
            if keys.get(&user).is_some_and(|e| e.put == put) {
                keys.remove(&user);
            }
        });
    }

    pub(super) fn purge(&self, user: UserId) -> bool {
        self.lock().remove(&user).is_some()
    }

    pub(super) fn left(&self, user: UserId) -> Option<Duration> {
        let left = self.lock().get(&user)?.expires.saturating_duration_since(Instant::now());
        (!left.is_zero()).then_some(left)
    }

    pub(super) fn open(&self, user: UserId, aad: &[u8], record: &Record) -> Option<Secret> {
        let mut keys = self.lock();
        let entry = keys.get(&user)?;
        let opened = (Instant::now() < entry.expires).then(|| open_with(&entry.key, aad, record).ok()).flatten();
        if opened.is_none() {
            keys.remove(&user);
        }
        opened
    }
}
