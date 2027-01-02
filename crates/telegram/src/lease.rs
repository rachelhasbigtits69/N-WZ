//! Shared load table for helper bots, helper users and the user session. `Seat`: a transfer-capable client; `Loads`:
//! `lease` and `lease_within` pick the least loaded; `Lease`: frees the seat on drop. Stream bots are never leased for
//! transfers.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};

use vaegram::Client;

use crate::pool::Clients;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Seat {
    HelperBot(usize),
    HelperUser(usize),
    User,
    StreamBot(usize),
}

impl Clients {
    pub fn seats(&self) -> impl Iterator<Item = Seat> + use<> {
        let bots = (0..self.helper_bots.len()).map(Seat::HelperBot);
        let users = (0..self.helper_users.len()).map(Seat::HelperUser);
        bots.chain(users).chain(self.user.is_some().then_some(Seat::User))
    }

    #[must_use]
    pub fn seat(&self, seat: Seat) -> Option<&Client> {
        match seat {
            Seat::HelperBot(n) => self.helper_bots.get(n),
            Seat::HelperUser(n) => self.helper_users.get(n),
            Seat::User => self.user.as_ref(),
            Seat::StreamBot(n) => self.stream_bots.get(n),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Loads(Arc<Mutex<BTreeMap<Seat, usize>>>);

impl Loads {
    #[must_use]
    pub fn lease(&self, seats: impl IntoIterator<Item = Seat>) -> Option<Lease> {
        let mut loads = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let seat = seats.into_iter().min_by_key(|seat| loads.get(seat).copied().unwrap_or(0))?;
        *loads.entry(seat).or_default() += 1;
        Some(Lease { seat, loads: self.clone() })
    }

    #[must_use]
    pub fn lease_within(&self, seats: impl IntoIterator<Item = Seat>, max: usize) -> Option<Lease> {
        let mut loads = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let seat = seats
            .into_iter()
            .map(|seat| (seat, loads.get(&seat).copied().unwrap_or(0)))
            .filter(|&(_, load)| load < max)
            .min_by_key(|&(_, load)| load)?
            .0;
        *loads.entry(seat).or_default() += 1;
        Some(Lease { seat, loads: self.clone() })
    }

    #[must_use]
    pub fn load(&self, seat: Seat) -> usize {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).get(&seat).copied().unwrap_or(0)
    }
}

#[derive(Debug)]
pub struct Lease {
    seat: Seat,
    loads: Loads,
}

impl Lease {
    #[must_use]
    pub const fn seat(&self) -> Seat {
        self.seat
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        let mut loads = self.loads.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(load) = loads.get_mut(&self.seat) {
            *load -= 1;
            if *load == 0 {
                loads.remove(&self.seat);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Loads, Seat};

    #[test]
    fn the_least_loaded_seat_is_leased_and_dropping_the_lease_frees_it() {
        let loads = Loads::default();
        let seats = [Seat::HelperBot(0), Seat::HelperBot(1), Seat::HelperBot(2)];
        let held: Vec<_> = [0, 0, 2].iter().map(|&n| loads.lease([seats[n]])).collect();
        let lease = loads.lease(seats).unwrap();
        assert_eq!(lease.seat(), Seat::HelperBot(1));
        drop(lease);
        assert_eq!(loads.load(Seat::HelperBot(1)), 0);
        drop(held);
        assert_eq!(loads.load(Seat::HelperBot(0)), 0);
        assert!(loads.lease([]).is_none());
        let full = Loads::default();
        let _held = [full.lease([seats[0]]), full.lease([seats[0]])];
        assert!(full.lease_within([seats[0]], 2).is_none());
        assert_eq!(full.lease_within(seats, 2).map(|l| l.seat()), Some(Seat::HelperBot(1)));
    }
}
