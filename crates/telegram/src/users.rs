//! Clients for users' own sessions, capped, idle-closed and least-recently-used evicted. `Users`: `get`, `insert`,
//! `forget`, `clear`; `generation`: detects logins that lost to a lock; `Held`: keeps a client in use. A held client
//! closes only on reload or changed string. Limit: one client per user.

use std::collections::HashMap;
use std::collections::hash_map::Entry as Slot;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio::time::Instant;
use vaegram::Client;

static LOGINS: AtomicU64 = AtomicU64::new(0);

struct Entry {
    client: Client,
    string: String,
    login: u64,
    used: Instant,
    holders: usize,
    forgotten: bool,
}

#[derive(Clone, Default)]
pub(crate) struct Users(Arc<Mutex<HashMap<u64, Entry>>>, Arc<Mutex<HashMap<u64, u64>>>);

impl std::fmt::Debug for Users {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Users").field("clients", &self.lock().len()).finish()
    }
}

#[derive(Debug)]
pub struct Held {
    client: Client,
    users: Users,
    user: u64,
    login: u64,
}

impl Held {
    #[must_use]
    pub fn client(&self) -> &Client {
        &self.client
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        let mut users = self.users.lock();
        if let Some(entry) = users.get_mut(&self.user).filter(|e| e.login == self.login) {
            entry.holders = entry.holders.saturating_sub(1);
            entry.used = Instant::now();
            if entry.forgotten && entry.holders == 0 {
                close(&mut users, self.user);
            }
        }
    }
}

fn close(users: &mut HashMap<u64, Entry>, user: u64) {
    if let Some(old) = users.remove(&user) {
        old.client.stop();
    }
}

impl Users {
    fn lock(&self) -> MutexGuard<'_, HashMap<u64, Entry>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn generation(&self, user: u64) -> u64 {
        self.1.lock().unwrap_or_else(PoisonError::into_inner).get(&user).copied().unwrap_or(0)
    }

    pub(crate) fn len(&self) -> usize {
        self.lock().len()
    }

    fn hold(&self, user: u64, entry: &mut Entry) -> Held {
        entry.holders += 1;
        entry.used = Instant::now();
        Held { client: entry.client.clone(), users: self.clone(), user, login: entry.login }
    }

    pub(crate) fn get(&self, user: u64, string: &str) -> Option<Held> {
        let mut users = self.lock();
        let entry = users.get_mut(&user).filter(|e| e.string == string && !e.forgotten)?;
        Some(self.hold(user, entry))
    }

    pub(crate) fn insert(
        &self,
        user: u64,
        generation: u64,
        string: &str,
        client: Client,
        max: usize,
        idle: Duration,
    ) -> Option<Held> {
        let mut users = self.lock();
        if self.generation(user) != generation {
            client.stop();
            return None;
        }
        while users.len() >= max.max(1) && !users.contains_key(&user) {
            let free = users.iter().filter(|(_, e)| e.holders == 0);
            let Some(oldest) = free.min_by_key(|(_, e)| e.used).map(|(id, _)| *id) else { break };
            if let Some(old) = users.remove(&oldest) {
                old.client.stop();
            }
        }
        let login = LOGINS.fetch_add(1, Ordering::Relaxed);
        let fresh = Entry {
            client: client.clone(),
            string: string.to_owned(),
            login,
            used: Instant::now(),
            holders: 0,
            forgotten: false,
        };
        let entry = match users.entry(user) {
            Slot::Occupied(kept) if kept.get().string == string && !kept.get().forgotten => {
                client.stop();
                kept.into_mut()
            }
            Slot::Occupied(mut replaced) => {
                replaced.insert(fresh).client.stop();
                replaced.into_mut()
            }
            Slot::Vacant(slot) => slot.insert(fresh),
        };
        if entry.login == login && !idle.is_zero() {
            tokio::spawn(self.clone().close_when_idle(user, login, idle));
        }
        Some(self.hold(user, entry))
    }

    async fn close_when_idle(self, user: u64, login: u64, idle: Duration) {
        loop {
            let due = match self.lock().get(&user).filter(|e| e.login == login) {
                None => return,
                Some(e) if e.holders > 0 => Instant::now() + idle,
                Some(e) => e.used + idle,
            };
            tokio::time::sleep_until(due).await;
            let mut users = self.lock();
            let idle = |e: &Entry| e.login == login && e.holders == 0 && e.used + idle <= Instant::now();
            if users.get(&user).is_some_and(idle) {
                if let Some(old) = users.remove(&user) {
                    old.client.stop();
                }
                return;
            }
        }
    }

    pub(crate) fn forget(&self, user: u64) {
        *self.1.lock().unwrap_or_else(PoisonError::into_inner).entry(user).or_default() += 1;
        let mut users = self.lock();
        let Some(entry) = users.get_mut(&user) else { return };
        entry.forgotten = true;
        drop(std::mem::take(&mut entry.string));
        if entry.holders == 0 {
            close(&mut users, user);
        }
    }

    pub(crate) fn clear(&self) {
        self.lock().drain().for_each(|(_, e)| e.client.stop());
    }

    #[cfg(test)]
    pub(crate) fn ids(&self) -> Vec<u64> {
        let mut ids: Vec<u64> = self.lock().keys().copied().collect();
        ids.sort_unstable();
        ids
    }
}
