//! The audit log: one append-only entry per security-relevant action, trimmed by age. `record`: appends, only logging
//! store errors; `stranger`: unproven callers, rate-limited per minute so they can't flood it; `newest`: latest
//! entries; `trim`: drops old ones.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, UNIX_EPOCH};

use rmlx_store::{AuditEntry, Record, Store, StoreError};
use rmlx_types::{Actor, Surface, UserId};
use tracing::warn;

use crate::clock::Clock;

const STRANGERS_PER_MINUTE: u32 = 30;

#[derive(Debug)]
pub struct Audit {
    store: Arc<dyn Store>,
    clock: Arc<dyn Clock>,
    last: Mutex<(u64, u32)>,
    strangers: Mutex<(u64, u32)>,
}

impl Audit {
    #[must_use]
    pub fn new(store: Arc<dyn Store>, clock: Arc<dyn Clock>) -> Self {
        Self { store, clock, last: Mutex::new((0, 0)), strangers: Mutex::new((0, 0)) }
    }

    pub async fn record(&self, actor: &Actor, action: &str, target: &str, result: &str) {
        let time = self.millis();
        let seq = {
            let mut last = self.last.lock().unwrap_or_else(PoisonError::into_inner);
            *last = if last.0 == time { (time, last.1 + 1) } else { (time, 0) };
            last.1
        };
        let entry = AuditEntry {
            time,
            seq,
            actor: actor.user,
            surface: actor.surface,
            action: action.into(),
            target: target.into(),
            result: result.into(),
        };
        if let Err(error) = self.store.save(&entry).await {
            warn!(%error, action, "the audit entry wasn't stored");
        }
    }

    pub async fn stranger(&self, surface: Surface, action: &str, target: &str, result: &str) {
        let minute = self.millis() / 60_000;
        {
            let mut seen = self.strangers.lock().unwrap_or_else(PoisonError::into_inner);
            if seen.0 != minute {
                *seen = (minute, 0);
            }
            if seen.1 >= STRANGERS_PER_MINUTE {
                return;
            }
            seen.1 += 1;
        }
        self.record(&Actor { user: UserId(0), surface }, action, target, result).await;
    }

    pub async fn newest(&self, count: usize) -> Result<Vec<AuditEntry>, StoreError> {
        let mut all = self.store.load_all::<AuditEntry>().await?;
        all.sort_by_key(|e| (e.time, e.seq));
        Ok(all.split_off(all.len().saturating_sub(count)))
    }

    pub(crate) async fn trim(&self, keep: Duration) -> Result<(), StoreError> {
        let before = self.millis().saturating_sub(u64::try_from(keep.as_millis()).unwrap_or(u64::MAX));
        for entry in self.store.load_all::<AuditEntry>().await? {
            if entry.time < before {
                self.store.remove::<AuditEntry>(entry.key()).await?;
            }
        }
        Ok(())
    }

    fn millis(&self) -> u64 {
        self.clock.now().duration_since(UNIX_EPOCH).map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::{Duration, SystemTime};

    use rmlx_types::{Actor, Surface, UserId};

    use super::Audit;
    use crate::clock::FixedClock;

    #[tokio::test]
    async fn entries_list_in_order_and_old_ones_are_trimmed() {
        let dir = tempfile::tempdir().unwrap();
        let store = rmlx_store::open(dir.path(), None, "rmlx").await.unwrap();
        let clock = Arc::new(FixedClock::new(SystemTime::UNIX_EPOCH + Duration::from_secs(1 << 30)));
        let audit = Audit::new(store, Arc::clone(&clock) as _);
        let actor = Actor { user: UserId(1), surface: Surface::Telegram };
        audit.record(&actor, "old", "", "ok").await;
        clock.advance(Duration::from_secs(91 * 86_400));
        for action in ["a", "b", "c"] {
            audit.record(&actor, action, "", "ok").await;
        }
        audit.trim(Duration::from_secs(90 * 86_400)).await.unwrap();
        let actions: Vec<_> = audit.newest(10).await.unwrap().into_iter().map(|e| e.action).collect();
        assert_eq!(actions, ["a", "b", "c"]);
        assert_eq!(audit.newest(2).await.unwrap()[0].action, "b");
    }

    #[tokio::test]
    async fn strangers_are_recorded_but_bounded_per_minute() {
        let dir = tempfile::tempdir().unwrap();
        let store = rmlx_store::open(dir.path(), None, "rmlx").await.unwrap();
        let clock = Arc::new(FixedClock::new(SystemTime::UNIX_EPOCH + Duration::from_secs(1 << 30)));
        let audit = Audit::new(store, Arc::clone(&clock) as _);
        for _ in 0..40 {
            audit.stranger(Surface::Web, "web_login", "widget 1.2.3.4", "failed").await;
        }
        assert_eq!(audit.newest(100).await.unwrap().len(), 30);
        clock.advance(Duration::from_secs(60));
        audit.stranger(Surface::Web, "web_login", "init_data 1.2.3.4", "failed").await;
        let all = audit.newest(100).await.unwrap();
        assert_eq!((all.len(), all[30].actor), (31, UserId(0)));
    }
}
