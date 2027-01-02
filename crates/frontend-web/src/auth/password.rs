//! The login attempt limit, counted before any password, link or signature check, right or wrong. `Attempts::allow`: 5
//! attempts a minute per address (IPv6: per /64) and 300 per account, so one stranger can't lock an account and
//! guessing stays useless; `Key`: what is counted.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Mutex, PoisonError};

use crate::http::limits::prefix;

const PER_ADDRESS: u32 = 5;
const PER_ACCOUNT: u32 = 300;
const WINDOW: u64 = 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Key {
    Addr(IpAddr),
    Password,
    Widget(i64),
}

#[derive(Debug, Default)]
pub struct Attempts(Mutex<HashMap<Key, (u64, u32)>>);

impl Key {
    pub fn address(ip: IpAddr) -> Self {
        Self::Addr(prefix(ip))
    }

    const fn limit(self) -> u32 {
        match self {
            Self::Addr(_) => PER_ADDRESS,
            Self::Password | Self::Widget(_) => PER_ACCOUNT,
        }
    }
}

impl Attempts {
    #[must_use]
    pub fn allow(&self, keys: &[Key], now: u64) -> bool {
        let mut table = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        table.retain(|_, (start, _)| start.checked_add(WINDOW).is_some_and(|end| now < end));
        if keys.iter().any(|key| table.get(key).is_some_and(|&(_, count)| count >= key.limit())) {
            return false;
        }
        for &key in keys {
            table.entry(key).and_modify(|(_, count)| *count += 1).or_insert((now, 1));
        }
        true
    }
}
