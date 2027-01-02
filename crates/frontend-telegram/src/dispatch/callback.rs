//! Button data and menus; data carries no authority, each press is checked against the server's record of its message.
//! `Data`: `area:action:args`, at most 64 bytes; `Menus`: bounded record of sent menus, `open`, `close`, `press` with
//! owner and expiry checks.

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::sync::{Mutex, PoisonError};
use std::time::SystemTime;

use rmlx_types::UserId;
use serde::{Deserialize, Serialize};
use thiserror::Error;

pub const MAX_DATA: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Data {
    area: String,
    action: String,
    args: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum CallbackError {
    #[error("not `<area>:<action>:<args>` within {MAX_DATA} bytes")]
    Malformed,
    #[error("no menu is open on this message")]
    Unknown,
    #[error("the menu expired")]
    Expired,
    #[error("the menu is someone else's")]
    NotYours,
    #[error("the data names an area the menu doesn't have")]
    Forged,
}

impl CallbackError {
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::Malformed | Self::Unknown | Self::Forged => "tg.press.invalid",
            Self::Expired => "tg.press.expired",
            Self::NotYours => "tg.press.not_yours",
        }
    }
}

impl Data {
    pub fn new(area: &str, action: &str, args: &str) -> Result<Self, CallbackError> {
        let word =
            |w: &str| !w.is_empty() && w.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
        let len = area.len() + action.len() + 1 + if args.is_empty() { 0 } else { args.len() + 1 };
        if !word(area) || !word(action) || len > MAX_DATA {
            return Err(CallbackError::Malformed);
        }
        Ok(Self { area: area.into(), action: action.into(), args: args.into() })
    }

    pub fn parse(data: &str) -> Result<Self, CallbackError> {
        let mut parts = data.splitn(3, ':');
        let (Some(area), Some(action)) = (parts.next(), parts.next()) else { return Err(CallbackError::Malformed) };
        Self::new(area, action, parts.next().unwrap_or_default())
    }

    #[must_use]
    pub fn area(&self) -> &str {
        &self.area
    }

    #[must_use]
    pub fn action(&self) -> &str {
        &self.action
    }

    #[must_use]
    pub fn args(&self) -> &str {
        &self.args
    }
}

impl fmt::Display for Data {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.area, self.action)?;
        if !self.args.is_empty() {
            write!(f, ":{}", self.args)?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Menu {
    pub area: &'static str,
    pub owner: Option<UserId>,
    pub expires: SystemTime,
}

type Key = (i64, i64);

#[derive(Debug)]
pub struct Menus {
    bound: usize,
    inner: Mutex<Inner>,
}

#[derive(Debug, Default)]
struct Inner {
    menus: HashMap<Key, (Menu, u64)>,
    order: BTreeMap<u64, Key>,
    next: u64,
}

impl Menus {
    #[must_use]
    pub fn new(bound: usize) -> Self {
        Self { bound, inner: Mutex::default() }
    }

    pub fn open(&self, chat: i64, message: i64, menu: Menu) {
        let mut inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        let Inner { menus, order, next } = &mut *inner;
        *next += 1;
        if let Some((_, old)) = menus.insert((chat, message), (menu, *next)) {
            order.remove(&old);
        }
        order.insert(*next, (chat, message));
        while menus.len() > self.bound {
            let Some((_, oldest)) = order.pop_first() else { break };
            menus.remove(&oldest);
        }
    }

    pub fn close(&self, chat: i64, message: i64) -> bool {
        let mut inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        let Some((_, seq)) = inner.menus.remove(&(chat, message)) else { return false };
        inner.order.remove(&seq);
        true
    }

    pub fn press(
        &self,
        chat: i64,
        message: i64,
        user: UserId,
        data: &str,
        now: SystemTime,
    ) -> Result<Data, CallbackError> {
        let data = Data::parse(data)?;
        let inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        let (menu, _) = inner.menus.get(&(chat, message)).ok_or(CallbackError::Unknown)?;
        if now >= menu.expires {
            return Err(CallbackError::Expired);
        }
        if menu.owner.is_some_and(|owner| owner != user) {
            return Err(CallbackError::NotYours);
        }
        if menu.area != data.area {
            return Err(CallbackError::Forged);
        }
        Ok(data)
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, SystemTime};

    use rmlx_types::UserId;

    use super::{CallbackError, Data, MAX_DATA, Menu, Menus};

    const ME: UserId = UserId(1);

    fn menus() -> (Menus, SystemTime) {
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1000);
        let menus = Menus::new(8);
        menus.open(-5, 10, Menu { area: "status", owner: None, expires: now + Duration::from_secs(60) });
        menus.open(-5, 11, Menu { area: "log", owner: Some(ME), expires: now + Duration::from_secs(60) });
        (menus, now)
    }

    #[test]
    fn data_round_trips_and_stays_within_64_bytes() {
        let data = Data::new("status", "nex", "2:all").unwrap();
        assert_eq!(data.to_string(), "status:nex:2:all");
        assert_eq!(Data::parse("status:nex:2:all"), Ok(data));
        assert_eq!(Data::parse("status:ref").unwrap().to_string(), "status:ref");
        assert!(Data::new("a", "b", &"x".repeat(MAX_DATA - 4)).is_ok());
        assert_eq!(Data::new("a", "b", &"x".repeat(MAX_DATA - 3)), Err(CallbackError::Malformed));
        for bad in ["status", ":ref", "status:", "Status:ref", "st atus:ref", ""] {
            assert_eq!(Data::parse(bad), Err(CallbackError::Malformed), "{bad}");
        }
    }

    #[test]
    fn a_press_is_checked_against_the_menu_it_came_from() {
        let (menus, now) = menus();
        let later = now + Duration::from_secs(60);
        assert_eq!(menus.press(-5, 10, UserId(9), "status:ref", now).unwrap().action(), "ref");
        assert_eq!(menus.press(-5, 11, ME, "log:disp", now).unwrap().area(), "log");
        assert_eq!(menus.press(-5, 10, ME, "log:disp", now), Err(CallbackError::Forged));
        assert_eq!(menus.press(-5, 11, UserId(9), "log:disp", now), Err(CallbackError::NotYours));
        assert_eq!(menus.press(-5, 12, ME, "status:ref", now), Err(CallbackError::Unknown));
        assert_eq!(menus.press(-6, 10, ME, "status:ref", now), Err(CallbackError::Unknown));
        assert_eq!(menus.press(-5, 10, ME, "status:ref", later), Err(CallbackError::Expired));
        let long = format!("status:ref:{}", "x".repeat(MAX_DATA));
        assert_eq!(menus.press(-5, 10, ME, &long, now), Err(CallbackError::Malformed));
        menus.close(-5, 10);
        assert_eq!(menus.press(-5, 10, ME, "status:ref", now), Err(CallbackError::Unknown));
    }

    #[test]
    fn past_its_bound_the_oldest_menu_is_forgotten() {
        let now = SystemTime::UNIX_EPOCH;
        let menu = || Menu { area: "a", owner: None, expires: now + Duration::from_secs(1) };
        let menus = Menus::new(2);
        menus.open(1, 1, menu());
        menus.open(1, 2, menu());
        menus.open(1, 1, menu());
        menus.open(1, 3, menu());
        assert_eq!(menus.press(1, 2, ME, "a:x", now), Err(CallbackError::Unknown));
        assert!(menus.press(1, 1, ME, "a:x", now).is_ok());
        assert!(menus.press(1, 3, ME, "a:x", now).is_ok());
    }
}
