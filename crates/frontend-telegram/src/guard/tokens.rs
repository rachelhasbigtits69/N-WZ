//! Single-use tokens and the `/login` lockout, in bounded memory. `Token`: 128 random bits, compared in constant time;
//! `Tokens`: one per user, `issue`, `check`, `redeem`; `Lockout`: five wrong passwords lock for 15 minutes; `payload`,
//! `parse_payload`: the verify link's `/start` text.

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::str::FromStr;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime};

use rmlx_types::UserId;

const BOUND: usize = 10_000;
const TRIES: u32 = 5;
const LOCK: Duration = Duration::from_secs(15 * 60);

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Token([u8; 16]);

impl fmt::Debug for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Token(..)")
    }
}

impl fmt::Display for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.iter().try_for_each(|b| write!(f, "{b:02x}"))
    }
}

impl FromStr for Token {
    type Err = ();

    fn from_str(s: &str) -> Result<Self, ()> {
        if s.len() != 32 || !s.is_ascii() {
            return Err(());
        }
        let mut bytes = [0; 16];
        for (b, pair) in bytes.iter_mut().zip(s.as_bytes().chunks(2)) {
            *b = std::str::from_utf8(pair).ok().and_then(|p| u8::from_str_radix(p, 16).ok()).ok_or(())?;
        }
        Ok(Self(bytes))
    }
}

impl Token {
    fn same(&self, other: &Self) -> bool {
        same(&self.0, &other.0)
    }
}

#[must_use]
pub fn same(a: &[u8], b: &[u8]) -> bool {
    let diff = a.iter().zip(b).fold(a.len() ^ b.len(), |d, (x, y)| d | usize::from(x ^ y));
    std::hint::black_box(diff) == 0
}

#[derive(Debug)]
struct Table<V> {
    bound: usize,
    inner: Mutex<Inner<V>>,
}

#[derive(Debug)]
struct Inner<V> {
    entries: HashMap<UserId, (V, u64)>,
    order: BTreeMap<u64, UserId>,
    next: u64,
}

impl<V> Table<V> {
    fn new(bound: usize) -> Self {
        Self { bound, inner: Mutex::new(Inner { entries: HashMap::new(), order: BTreeMap::new(), next: 0 }) }
    }

    fn lock(&self) -> MutexGuard<'_, Inner<V>> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl<V> Inner<V> {
    fn insert(&mut self, user: UserId, value: V, bound: usize) {
        self.next += 1;
        if let Some((_, old)) = self.entries.insert(user, (value, self.next)) {
            self.order.remove(&old);
        }
        self.order.insert(self.next, user);
        while self.entries.len() > bound {
            let Some((_, oldest)) = self.order.pop_first() else { break };
            self.entries.remove(&oldest);
        }
    }

    fn remove(&mut self, user: UserId) -> Option<V> {
        let (value, seq) = self.entries.remove(&user)?;
        self.order.remove(&seq);
        Some(value)
    }
}

#[derive(Debug)]
pub struct Tokens(Table<(Token, SystemTime)>);

impl Default for Tokens {
    fn default() -> Self {
        Self::new(BOUND)
    }
}

impl Tokens {
    #[must_use]
    pub fn new(bound: usize) -> Self {
        Self(Table::new(bound))
    }

    pub fn issue(&self, user: UserId, ttl: Duration, now: SystemTime) -> Result<Token, getrandom::Error> {
        let mut bytes = [0; 16];
        getrandom::fill(&mut bytes)?;
        let token = Token(bytes);
        self.0.lock().insert(user, (token, now + ttl), self.0.bound);
        Ok(token)
    }

    #[must_use]
    pub fn check(&self, user: UserId, token: &Token, now: SystemTime) -> bool {
        self.0.lock().entries.get(&user).is_some_and(|((t, expires), _)| now < *expires && t.same(token))
    }

    #[must_use]
    pub fn redeem(&self, user: UserId, token: &Token, now: SystemTime) -> bool {
        let mut inner = self.0.lock();
        let valid = inner.entries.get(&user).is_some_and(|((t, expires), _)| now < *expires && t.same(token));
        if valid {
            inner.remove(user);
        }
        valid
    }
}

#[derive(Debug)]
pub struct Lockout(Table<(u32, SystemTime)>);

impl Default for Lockout {
    fn default() -> Self {
        Self::new(BOUND)
    }
}

impl Lockout {
    #[must_use]
    pub fn new(bound: usize) -> Self {
        Self(Table::new(bound))
    }

    #[must_use]
    pub fn locked(&self, user: UserId, now: SystemTime) -> Option<Duration> {
        let inner = self.0.lock();
        let ((tries, until), _) = inner.entries.get(&user)?;
        (*tries >= TRIES).then(|| until.duration_since(now).ok()).flatten().filter(|d| !d.is_zero())
    }

    pub fn fail(&self, user: UserId, now: SystemTime) {
        let mut inner = self.0.lock();
        let tries = match inner.entries.get(&user) {
            Some(((tries, until), _)) if *tries < TRIES || now < *until => tries + 1,
            _ => 1,
        };
        inner.insert(user, (tries, now + LOCK), self.0.bound);
    }

    pub fn clear(&self, user: UserId) {
        self.0.lock().remove(user);
    }
}

pub(crate) fn payload(token: &Token, telegram: i64) -> String {
    format!("{token}-{telegram}")
}

pub(crate) fn parse_payload(payload: &str) -> Option<(Token, i64)> {
    let (token, telegram) = payload.split_once('-')?;
    Some((token.parse().ok()?, telegram.parse().ok()?))
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, SystemTime};

    use rmlx_types::UserId;

    use super::{Lockout, Token, Tokens, same};

    const A: UserId = UserId(1);
    const B: UserId = UserId(2);
    const TTL: Duration = Duration::from_secs(60);

    fn now() -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_secs(1_000)
    }

    #[test]
    fn a_token_works_once_for_its_user_before_it_expires() {
        let tokens = Tokens::default();
        let token = tokens.issue(A, TTL, now()).unwrap();
        assert!(!tokens.check(B, &token, now()), "another user's");
        assert!(tokens.check(A, &token, now()));
        assert!(tokens.redeem(A, &token, now()));
        assert!(!tokens.redeem(A, &token, now()), "used twice");

        let token = tokens.issue(A, TTL, now()).unwrap();
        assert!(!tokens.redeem(A, &token, now() + TTL), "expired");
        assert!(!tokens.redeem(A, &tokens.issue(B, TTL, now()).unwrap(), now()), "issued to another user");
    }

    #[test]
    fn a_new_token_replaces_the_users_old_one() {
        let tokens = Tokens::default();
        let old = tokens.issue(A, TTL, now()).unwrap();
        let new = tokens.issue(A, TTL, now()).unwrap();
        assert_ne!(old, new);
        assert!(!tokens.check(A, &old, now()));
        assert!(tokens.redeem(A, &new, now()));
    }

    #[test]
    fn tokens_print_and_parse_as_32_hex_digits() {
        let token = Tokens::default().issue(A, TTL, now()).unwrap();
        let text = token.to_string();
        assert_eq!(text.len(), 32);
        assert_eq!(text.parse::<Token>(), Ok(token));
        assert!("xyz".parse::<Token>().is_err());
        assert!("0".repeat(33).parse::<Token>().is_err());
        assert!(!format!("{token:?}").contains(&text), "Debug hides it");
    }

    #[test]
    fn same_compares_whole_values() {
        assert!(same(b"hunter2", b"hunter2"));
        assert!(!same(b"hunter2", b"hunter3"));
        assert!(!same(b"hunter2", b"hunter"));
        assert!(!same(b"", b"x"));
    }

    #[test]
    fn the_table_forgets_the_oldest_past_its_bound() {
        let tokens = Tokens::new(2);
        let first = tokens.issue(UserId(10), TTL, now()).unwrap();
        let second = tokens.issue(UserId(11), TTL, now()).unwrap();
        tokens.issue(UserId(12), TTL, now()).unwrap();
        assert!(!tokens.check(UserId(10), &first, now()));
        assert!(tokens.check(UserId(11), &second, now()));
    }

    #[test]
    fn five_failures_lock_for_fifteen_minutes() {
        let lockout = Lockout::default();
        for _ in 0..4 {
            lockout.fail(A, now());
        }
        assert_eq!(lockout.locked(A, now()), None);
        lockout.fail(A, now());
        assert_eq!(lockout.locked(A, now() + Duration::from_secs(60)), Some(Duration::from_secs(14 * 60)));
        assert_eq!(lockout.locked(B, now()), None);
        let later = now() + Duration::from_secs(15 * 60);
        assert_eq!(lockout.locked(A, later), None);
        lockout.fail(A, later);
        assert_eq!(lockout.locked(A, later), None, "the count starts again");
        lockout.clear(A);
        let bounded = Lockout::new(1);
        for _ in 0..5 {
            bounded.fail(A, now());
        }
        bounded.fail(B, now());
        assert_eq!(bounded.locked(A, now()), None);
    }
}
