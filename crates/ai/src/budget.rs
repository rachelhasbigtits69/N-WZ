//! Daily token budgets per user and for the bot, in memory, reset at midnight in `TIMEZONE`; a user's own API key
//! spends neither. `Limits::of`: today's limits from settings; `tokens`: usage with cache reads at a tenth;
//! `Budget::check`: refuses a spent day before the model; `Budget::charge`: counts one turn's usage.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use rmlx_engine::clock::{self, Clock};
use rmlx_engine::core::Core;
use rmlx_types::{OptionValue, UserId};

use crate::llm::Usage;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Limits {
    pub user: u64,
    pub bot: u64,
    pub zone: String,
}

impl Limits {
    #[must_use]
    pub fn of(core: &Core) -> Self {
        let tokens = |key, default| match core.setting(key) {
            Some(OptionValue::Int(n)) => u64::try_from(n).unwrap_or(0),
            _ => default,
        };
        let zone = match core.setting("TIMEZONE") {
            Some(OptionValue::Str(zone)) => zone,
            _ => "UTC".into(),
        };
        Self { user: tokens("AI_USER_DAILY_TOKENS", 100_000), bot: tokens("AI_BOT_DAILY_TOKENS", 1_000_000), zone }
    }
}

#[must_use]
pub fn tokens(usage: Usage) -> u64 {
    u64::from(usage.input) + u64::from(usage.cache_write) + u64::from(usage.output) + u64::from(usage.cache_read) / 10
}

#[derive(Debug, Default)]
struct Day {
    date: Option<(i16, i8, i8)>,
    users: HashMap<UserId, u64>,
    bot: u64,
}

#[derive(Debug)]
pub struct Budget {
    clock: Arc<dyn Clock>,
    day: Mutex<Day>,
}

impl Budget {
    #[must_use]
    pub fn new(clock: Arc<dyn Clock>) -> Self {
        Self { clock, day: Mutex::default() }
    }

    fn today(&self, zone: &str) -> MutexGuard<'_, Day> {
        let now = clock::local(self.clock.now(), zone);
        let date = Some((now.year(), now.month(), now.day()));
        let mut day = self.day.lock().unwrap_or_else(PoisonError::into_inner);
        if day.date != date {
            *day = Day { date, ..Day::default() };
        }
        day
    }

    pub fn check(&self, user: UserId, own_key: bool, limits: &Limits) -> Result<(), &'static str> {
        if own_key {
            return Ok(());
        }
        let day = self.today(&limits.zone);
        if day.users.get(&user).copied().unwrap_or(0) >= limits.user {
            return Err("ai.budget");
        }
        if day.bot >= limits.bot {
            return Err("ai.budget_bot");
        }
        Ok(())
    }

    pub fn charge(&self, user: UserId, own_key: bool, usage: Usage, limits: &Limits) -> bool {
        if own_key {
            return true;
        }
        let spent = tokens(usage);
        let mut day = self.today(&limits.zone);
        day.bot = day.bot.saturating_add(spent);
        let bot = day.bot;
        let mine = day.users.entry(user).or_default();
        *mine = mine.saturating_add(spent);
        *mine < limits.user && bot < limits.bot
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::{Duration, UNIX_EPOCH};

    use rmlx_engine::clock::FixedClock;
    use rmlx_types::UserId;

    use super::{Budget, Limits};
    use crate::llm::Usage;

    fn usage(input: u32, cache_read: u32) -> Usage {
        Usage { input, output: 0, cache_read, cache_write: 0 }
    }

    #[test]
    fn a_spent_user_is_refused_until_local_midnight_and_an_own_key_is_never_counted() {
        let clock = Arc::new(FixedClock::new(UNIX_EPOCH + Duration::from_secs(1_700_000_000)));
        let budget = Budget::new(Arc::clone(&clock) as _);
        let limits = Limits { user: 1000, bot: 1500, zone: "Asia/Kolkata".into() };
        let (me, other, own) = (UserId(3), UserId(4), UserId(5));
        assert!(budget.charge(me, false, usage(900, 990), &limits), "cache reads count a tenth");
        assert!(!budget.charge(me, false, usage(1, 0), &limits));
        assert_eq!(budget.check(me, false, &limits), Err("ai.budget"));
        assert_eq!(budget.check(other, false, &limits), Ok(()));
        assert!(budget.charge(own, true, usage(10_000, 0), &limits));
        assert!(!budget.charge(other, false, usage(500, 0), &limits), "the bot's day is spent");
        assert_eq!(budget.check(other, false, &limits), Err("ai.budget_bot"));
        assert_eq!(budget.check(own, true, &limits), Ok(()));
        clock.advance(Duration::from_secs(20 * 3600 + 16 * 60 + 39));
        assert_eq!(budget.check(me, false, &limits), Err("ai.budget"));
        clock.advance(Duration::from_secs(1));
        assert_eq!(budget.check(me, false, &limits), Ok(()));
        assert_eq!(budget.check(other, false, &limits), Ok(()));
    }
}
