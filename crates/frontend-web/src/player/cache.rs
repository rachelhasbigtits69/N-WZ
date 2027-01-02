//! The player's bounded in-memory caches. `Shelf`: a small LRU map with expiry; `Vtt`: converted subtitles under a
//! byte cap; `Caches`: tracks, posters, playlists and merges; `lock_for`, `lock_build`: one conversion per track and
//! one build per token at a time.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime};

use bytes::Bytes;
use rmlx_types::{MsgRef, Tracks};
use tokio::sync::Mutex as AsyncMutex;

use super::playlist::{Listing, Merge};

const TRACKS_KEEP: usize = 128;
const POSTERS_KEEP: usize = 256;
const BODY_KEEP: usize = 64;
const POSTER_MISS: Duration = Duration::from_secs(300);
pub(super) const VTT_ENTRY_MAX: usize = 6 * 1024 * 1024;
const VTT_TOTAL_MAX: usize = 48 * 1024 * 1024;

fn held<T>(lock: &Mutex<T>) -> MutexGuard<'_, T> {
    lock.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Debug)]
struct Shelf<K, V> {
    cap: usize,
    entries: Vec<(K, Option<SystemTime>, V)>,
}

impl<K: Eq + Clone, V: Clone> Shelf<K, V> {
    fn new(cap: usize) -> Self {
        Self { cap, entries: Vec::new() }
    }

    fn get(&mut self, key: &K, now: SystemTime) -> Option<V> {
        let at = self.entries.iter().position(|(held, _, _)| held == key)?;
        let (key, until, value) = self.entries.remove(at);
        if until.is_some_and(|until| until <= now) {
            return None;
        }
        self.entries.push((key, until, value.clone()));
        Some(value)
    }

    fn put(&mut self, key: K, value: V, until: Option<SystemTime>) {
        self.entries.retain(|(held, _, _)| *held != key);
        self.entries.push((key, until, value));
        while self.entries.len() > self.cap {
            self.entries.remove(0);
        }
    }

    fn forget(&mut self, key: &K) {
        self.entries.retain(|(held, _, _)| held != key);
    }
}

#[derive(Debug, Default)]
struct Vtt {
    bytes: usize,
    order: Vec<(MsgRef, u32)>,
    map: HashMap<(MsgRef, u32), Bytes>,
}

impl Vtt {
    fn get(&mut self, key: &(MsgRef, u32)) -> Option<Bytes> {
        let data = self.map.get(key)?.clone();
        self.order.retain(|held| held != key);
        self.order.push(*key);
        Some(data)
    }

    fn keep(&mut self, key: (MsgRef, u32), data: Bytes) {
        if data.is_empty() || data.len() > VTT_ENTRY_MAX {
            return;
        }
        if let Some(old) = self.map.remove(&key) {
            self.bytes -= old.len();
            self.order.retain(|held| *held != key);
        }
        self.bytes += data.len();
        self.map.insert(key, data);
        self.order.push(key);
        while self.bytes > VTT_TOTAL_MAX && !self.order.is_empty() {
            let oldest = self.order.remove(0);
            if let Some(dropped) = self.map.remove(&oldest) {
                self.bytes -= dropped.len();
            }
        }
    }
}

type Locks = HashMap<(MsgRef, u32), Arc<AsyncMutex<()>>>;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum BuildKey {
    List(String),
    Merge(String),
}

type BuildLocks = HashMap<BuildKey, Arc<AsyncMutex<()>>>;

#[derive(Debug)]
pub(crate) struct Caches {
    tracks: Mutex<Shelf<MsgRef, Tracks>>,
    posters: Mutex<Shelf<String, Option<Bytes>>>,
    lists: Mutex<Shelf<String, Listing>>,
    merges: Mutex<Shelf<String, Merge>>,
    vtt: Mutex<Vtt>,
    inflight: Mutex<Locks>,
    builds: Mutex<BuildLocks>,
}

impl Default for Caches {
    fn default() -> Self {
        Self {
            tracks: Mutex::new(Shelf::new(TRACKS_KEEP)),
            posters: Mutex::new(Shelf::new(POSTERS_KEEP)),
            lists: Mutex::new(Shelf::new(BODY_KEEP)),
            merges: Mutex::new(Shelf::new(BODY_KEEP)),
            vtt: Mutex::default(),
            inflight: Mutex::default(),
            builds: Mutex::default(),
        }
    }
}

impl Caches {
    pub(super) fn tracks(&self, message: MsgRef, now: SystemTime) -> Option<Tracks> {
        held(&self.tracks).get(&message, now)
    }

    pub(super) fn set_tracks(&self, message: MsgRef, tracks: Tracks) {
        held(&self.tracks).put(message, tracks, None);
    }

    pub(super) fn poster(&self, token: &str, now: SystemTime) -> Option<Option<Bytes>> {
        held(&self.posters).get(&token.to_owned(), now)
    }

    pub(super) fn set_poster(&self, token: &str, poster: Option<Bytes>, now: SystemTime) {
        let until = if poster.is_some() { None } else { Some(now + POSTER_MISS) };
        held(&self.posters).put(token.to_owned(), poster, until);
    }

    pub(super) fn list(&self, token: &str, now: SystemTime) -> Option<Listing> {
        held(&self.lists).get(&token.to_owned(), now)
    }

    pub(super) fn set_list(&self, token: &str, listing: Listing, until: Option<SystemTime>) {
        held(&self.lists).put(token.to_owned(), listing, until);
    }

    pub(super) fn drop_list(&self, token: &str) {
        held(&self.lists).forget(&token.to_owned());
    }

    pub(super) fn merge(&self, token: &str, now: SystemTime) -> Option<Merge> {
        held(&self.merges).get(&token.to_owned(), now)
    }

    pub(super) fn set_merge(&self, token: &str, merged: Merge, until: Option<SystemTime>) {
        held(&self.merges).put(token.to_owned(), merged, until);
    }

    pub(super) fn drop_merge(&self, token: &str) {
        held(&self.merges).forget(&token.to_owned());
    }

    pub(super) fn vtt(&self, key: (MsgRef, u32)) -> Option<Bytes> {
        held(&self.vtt).get(&key)
    }

    pub(super) fn keep_vtt(&self, key: (MsgRef, u32), data: Bytes) {
        held(&self.vtt).keep(key, data);
    }

    pub(super) fn lock_for(&self, key: (MsgRef, u32)) -> Arc<AsyncMutex<()>> {
        held_live(&mut held(&self.inflight), &key)
    }

    pub(super) fn lock_build(&self, key: BuildKey) -> Arc<AsyncMutex<()>> {
        held_live(&mut held(&self.builds), &key)
    }
}

fn held_live<K: Eq + std::hash::Hash + Clone>(
    locks: &mut HashMap<K, Arc<AsyncMutex<()>>>,
    key: &K,
) -> Arc<AsyncMutex<()>> {
    if let Some(there) = locks.get(key) {
        if Arc::strong_count(there) > 1 {
            return Arc::clone(there);
        }
        locks.remove(key);
    }
    let fresh = Arc::new(AsyncMutex::new(()));
    locks.insert(key.clone(), Arc::clone(&fresh));
    fresh
}
