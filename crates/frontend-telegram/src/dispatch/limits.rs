//! Per-user command rate limit on the monotonic clock: `Limits::check` allows, gives one notice, then stays silent
//! until the window passes.

use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

pub const MAX: u32 = 10;
pub const WINDOW: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Run,
    Notice(Duration),
    Drop,
}

#[derive(Debug, Default)]
pub struct Limits(Mutex<HashMap<i64, (Instant, u32)>>);

impl Limits {
    pub fn check(&self, user: i64, now: Instant) -> Verdict {
        let mut users = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        users.retain(|_, (opened, _)| now.saturating_duration_since(*opened) < WINDOW);
        let (opened, count) = users.entry(user).or_insert((now, 0));
        *count = count.saturating_add(1);
        match *count {
            ..=MAX => Verdict::Run,
            n if n == MAX + 1 => Verdict::Notice(WINDOW.saturating_sub(now.saturating_duration_since(*opened))),
            _ => Verdict::Drop,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::{Limits, MAX, Verdict, WINDOW};

    #[test]
    fn the_command_over_the_limit_gets_one_notice_then_silence_until_the_window_passes() {
        let limits = Limits::default();
        let start = Instant::now();
        let at = |s: u64| start + Duration::from_secs(s);
        for i in 0..MAX {
            assert_eq!(limits.check(1, at(u64::from(i / 2))), Verdict::Run);
        }
        assert_eq!(limits.check(1, at(6)), Verdict::Notice(Duration::from_secs(4)));
        assert_eq!(limits.check(1, at(9)), Verdict::Drop);
        assert_eq!(limits.check(2, at(9)), Verdict::Run, "another user has their own window");
        assert_eq!(limits.check(1, start + WINDOW), Verdict::Run);
    }
}
