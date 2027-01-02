//! The daily limits: tasks, mirrored and leeched bytes per user, stored, and reset at midnight in `TIMEZONE`. Sudo and
//! owner are neither limited nor counted. `Daily::today`: a user's use; `task`: checks and counts one task; `undo`:
//! gives it back when it wasn't added; `size`: checks and counts the bytes a task hasn't paid for yet, never refusing a
//! finished clone. One lock from reading to writing keeps two tasks from sharing the last of a limit. `uncounted`: a
//! store that fails stops a task only when a limit is set.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering::SeqCst};
use std::time::UNIX_EPOCH;

use rmlx_store::{Store, StoreError, Usage};
use rmlx_types::{OptionValue, Role, Settings, UserId, readable};
use tracing::warn;

use super::gates::{Refusal, limit};
use crate::clock::{self, Clock};
use crate::runtime::queue::count;

#[derive(Debug)]
pub struct Daily {
    store: Arc<dyn Store>,
    clock: Arc<dyn Clock>,
    lock: tokio::sync::Mutex<()>,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Bytes<'a> {
    pub(crate) leech: bool,
    pub(crate) size: u64,
    pub(crate) paid: &'a AtomicU64,
    pub(crate) refuse: bool,
}

impl Daily {
    #[must_use]
    pub fn new(store: Arc<dyn Store>, clock: Arc<dyn Clock>) -> Self {
        Self { store, clock, lock: tokio::sync::Mutex::default() }
    }

    pub async fn today(&self, user: UserId, settings: &dyn Settings) -> Result<Usage, StoreError> {
        let zone = match settings.get("TIMEZONE") {
            Some(OptionValue::Str(zone)) => zone,
            _ => "UTC".into(),
        };
        let day = clock::local(self.clock.now(), &zone).date().to_string();
        let last = self.store.load::<Usage>(user.0).await?;
        Ok(match last {
            Some(usage) if usage.day == day => usage,
            old => Usage { user, day, tasks: 0, mirrored: 0, leeched: 0, last: old.map_or(0, |u| u.last) },
        })
    }

    pub(crate) async fn task(&self, user: UserId, role: Role, settings: &dyn Settings) -> Result<(), Refusal> {
        if role >= Role::Sudo {
            return Ok(());
        }
        let limit = count(settings, "DAILY_TASK_LIMIT");
        let _lock = self.lock.lock().await;
        let mut usage = match self.today(user, settings).await {
            Ok(usage) => usage,
            Err(error) => return uncounted(&error, limit > 0),
        };
        if limit > 0 && usage.tasks >= limit as u64 {
            return Err(Refusal::new("gate.daily_tasks", &[("limit", limit.to_string())]));
        }
        usage.tasks += 1;
        usage.last = self.clock.now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
        self.store.save(&usage).await.or_else(|error| uncounted(&error, limit > 0))
    }

    pub(crate) async fn undo(&self, user: UserId, role: Role, settings: &dyn Settings) {
        if role >= Role::Sudo {
            return;
        }
        let _lock = self.lock.lock().await;
        let undone = async {
            let mut usage = self.today(user, settings).await?;
            usage.tasks = usage.tasks.saturating_sub(1);
            self.store.save(&usage).await
        };
        if let Err(error) = undone.await {
            warn!(%error, "a task that wasn't added stays counted today");
        }
    }

    pub(crate) async fn size(
        &self,
        user: UserId,
        role: Role,
        settings: &dyn Settings,
        bytes: Bytes<'_>,
    ) -> Result<(), Refusal> {
        let Bytes { leech, size, paid, refuse } = bytes;
        if role >= Role::Sudo {
            return Ok(());
        }
        let (key, refusal) =
            if leech { ("DAILY_LEECH_LIMIT", "gate.daily_leech") } else { ("DAILY_MIRROR_LIMIT", "gate.daily_mirror") };
        let most = limit(settings, key).filter(|_| refuse).map(|(_, most)| most);
        let _lock = self.lock.lock().await;
        let already = paid.load(SeqCst);
        if size <= already {
            return Ok(());
        }
        let mut usage = match self.today(user, settings).await {
            Ok(usage) => usage,
            Err(error) => return uncounted(&error, most.is_some()),
        };
        let used = if leech { &mut usage.leeched } else { &mut usage.mirrored };
        if let Some(most) = most
            && used.saturating_sub(already).saturating_add(size) >= most
        {
            let args = [("limit", readable::size(most)), ("size", readable::size(size))];
            return Err(Refusal::new(refusal, &args));
        }
        *used = used.saturating_add(size - already);
        paid.store(size, SeqCst);
        self.store.save(&usage).await.or_else(|error| uncounted(&error, most.is_some()))
    }
}

fn uncounted(error: &StoreError, limited: bool) -> Result<(), Refusal> {
    warn!(%error, "today's use wasn't counted");
    if limited { Err(Refusal::new("auth.unavailable", &[])) } else { Ok(()) }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::Arc;
    use std::sync::atomic::AtomicU64;
    use std::time::{Duration, UNIX_EPOCH};

    use rmlx_types::{OptionValue, Role, Settings, UserId};

    use super::{Bytes, Daily};
    use crate::clock::FixedClock;

    const GIB: u64 = 1 << 30;
    const ME: UserId = UserId(3);

    struct Values(HashMap<&'static str, OptionValue>);

    impl Settings for Values {
        fn get(&self, key: &str) -> Option<OptionValue> {
            self.0.get(key).cloned()
        }
    }

    fn limits() -> Values {
        Values(HashMap::from([
            ("DAILY_TASK_LIMIT", OptionValue::Int(2)),
            ("DAILY_MIRROR_LIMIT", OptionValue::Float(10.0)),
            ("TIMEZONE", OptionValue::Str("Asia/Kolkata".into())),
        ]))
    }

    #[tokio::test]
    async fn the_last_task_of_a_day_goes_to_one_of_two_and_the_count_ends_at_local_midnight() {
        let dir = tempfile::tempdir().unwrap();
        let store = rmlx_store::open(dir.path(), None, "rmlx").await.unwrap();
        let clock = Arc::new(FixedClock::new(UNIX_EPOCH + Duration::from_secs(1_700_000_000)));
        let s = limits();
        let daily = Daily::new(Arc::clone(&store), Arc::clone(&clock) as _);
        assert_eq!(daily.task(ME, Role::User, &s).await, Ok(()));
        let two = tokio::join!(daily.task(ME, Role::User, &s), daily.task(ME, Role::User, &s));
        assert_eq!([two.0.is_ok(), two.1.is_ok()].iter().filter(|ok| **ok).count(), 1);

        let restarted = Daily::new(store, Arc::clone(&clock) as _);
        assert_eq!(restarted.task(ME, Role::User, &s).await.map_err(|r| r.key), Err("gate.daily_tasks"));
        assert_eq!(restarted.task(UserId(4), Role::User, &s).await, Ok(()));
        assert_eq!(restarted.task(ME, Role::Sudo, &s).await, Ok(()));
        restarted.undo(ME, Role::User, &s).await;
        assert_eq!(restarted.task(ME, Role::User, &s).await, Ok(()));
        clock.advance(Duration::from_secs(20 * 3600 + 16 * 60 + 39));
        assert!(restarted.task(ME, Role::User, &s).await.is_err());
        clock.advance(Duration::from_secs(1));
        assert_eq!(restarted.task(ME, Role::User, &s).await, Ok(()));
    }

    #[tokio::test]
    async fn bytes_count_once_per_task_and_two_tasks_cannot_share_what_is_left() {
        let dir = tempfile::tempdir().unwrap();
        let store = rmlx_store::open(dir.path(), None, "rmlx").await.unwrap();
        let clock = Arc::new(FixedClock::new(UNIX_EPOCH + Duration::from_secs(1_700_000_000)));
        let (daily, s) = (Daily::new(store, clock), limits());
        let task = |size, paid, refuse| daily.size(ME, Role::User, &s, Bytes { leech: false, size, paid, refuse });
        let (one, two, clone) = (AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0));
        let both = tokio::join!(task(6 * GIB, &one, true), task(6 * GIB, &two, true));
        assert_eq!((both.0, both.1.map_err(|r| r.key)), (Ok(()), Err("gate.daily_mirror")));
        assert_eq!(task(6 * GIB, &one, true).await, Ok(()));
        assert_eq!(task(7 * GIB, &one, true).await, Ok(()));
        assert_eq!(daily.today(ME, &s).await.unwrap().mirrored, 7 * GIB);
        assert_eq!(task(9 * GIB, &clone, false).await, Ok(()), "a finished clone is counted, not refused");
        assert_eq!(daily.today(ME, &s).await.unwrap().mirrored, 16 * GIB);
    }
}
