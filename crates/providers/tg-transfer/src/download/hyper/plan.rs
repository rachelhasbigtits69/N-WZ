//! How HyperDL splits a file and which helpers take it. `threads`: parts in parallel; `ranges`: one chunk-aligned part
//! per client, at least 1 MiB; `pick`: least loaded seats the mode allows, held until leases drop; `seats`: seats of
//! leases.

use std::ops::Range;

use rmlx_telegram::lease::{Lease, Loads, Seat};
use rmlx_types::Transmission;

const MIB: u64 = 1 << 20;
pub(crate) const CHUNK: u64 = 512 << 10;

pub(super) fn threads(setting: usize, clients: usize, cpus: usize) -> usize {
    if setting > 0 { setting } else { clients.min((2 * cpus).max(8)).max(2) }
}

pub(super) fn ranges(size: u64, clients: usize) -> Vec<Range<u64>> {
    let parts = if size < MIB { 1 } else { (clients as u64).clamp(1, size / MIB) };
    let len = (size / parts / CHUNK * CHUNK).max(CHUNK);
    (0..parts).map(|i| i * len..if i + 1 == parts { size } else { (i + 1) * len }).collect()
}

pub(super) fn pick(loads: &Loads, seats: &[Seat], mode: Transmission, want: usize) -> Vec<Lease> {
    let bot = |seat: &&Seat| matches!(seat, Seat::HelperBot(_));
    let bots: Vec<Seat> = seats.iter().filter(|s| mode != Transmission::User && bot(s)).copied().collect();
    let users: Vec<Seat> = seats.iter().filter(|s| mode != Transmission::Bot && !bot(s)).copied().collect();
    let count = want.min(bots.len() + users.len());
    let from_bots = if users.is_empty() { count } else { bots.len().min((count / 2).max(1)) };
    let from_users = users.len().min(count.saturating_sub(from_bots));
    let mut leases: Vec<Lease> = Vec::new();
    for (kind, take) in [(bots, from_bots), (users, from_users)] {
        for _ in 0..take {
            let free: Vec<Seat> = kind.iter().copied().filter(|s| leases.iter().all(|l| l.seat() != *s)).collect();
            leases.extend(loads.lease(free));
        }
    }
    leases
}

#[cfg(test)]
mod tests {
    use rmlx_telegram::lease::{Lease, Loads, Seat};
    use rmlx_types::Transmission;

    use super::{CHUNK, MIB, pick, ranges, threads};

    fn seats(leases: &[Lease]) -> Vec<Seat> {
        leases.iter().map(Lease::seat).collect()
    }

    #[test]
    fn parts_cover_the_file_once_without_a_gap() {
        for (size, clients, parts) in [(0, 4, 1), (MIB - 1, 4, 1), (3 * MIB + 7, 8, 3), (100 * MIB + 1, 4, 4)] {
            let got = ranges(size, clients);
            assert_eq!(got.len(), parts, "{size} over {clients}");
            assert_eq!((got[0].start, got[got.len() - 1].end), (0, size));
            assert!(got.windows(2).all(|w| w[0].end == w[1].start && w[1].start % CHUNK == 0));
        }
        assert_eq!((threads(0, 1, 4), threads(0, 30, 4), threads(0, 30, 16), threads(6, 1, 4)), (2, 8, 30, 6));
    }

    #[test]
    fn the_least_loaded_helpers_go_first_and_come_back_when_dropped() {
        use Seat::{HelperBot as Bot, HelperUser, User};
        let loads = Loads::default();
        let all = [Bot(0), Bot(1), HelperUser(0), User];
        let first = pick(&loads, &all, Transmission::Hybrid, 2);
        assert_eq!(seats(&first), [Bot(0), HelperUser(0)]);
        let second = pick(&loads, &all, Transmission::Hybrid, 2);
        assert_eq!(seats(&second), [Bot(1), User]);
        let bots = pick(&loads, &[Bot(0), Bot(1), Bot(2), User], Transmission::Bot, 8);
        assert_eq!(seats(&bots), [Bot(2), Bot(0), Bot(1)]);
        drop(first);
        assert_eq!(seats(&pick(&loads, &all, Transmission::User, 1)), [HelperUser(0)]);
        drop((second, bots));
    }
}
