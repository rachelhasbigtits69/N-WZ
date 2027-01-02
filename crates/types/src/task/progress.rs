//! Atomic progress providers write and readers snapshot. `Progress`: `advance`, `set_done`, `set_total`, `set_goal`,
//! `restart`, `snapshot`; `done` only grows within a stage; `Snapshot`, `Detail`, `TorrentStats`.

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, PoisonError};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TorrentStats {
    pub seeders: u32,
    pub leechers: u32,
    pub uploaded: u64,
    pub ratio_milli: u32,
    #[serde(default)]
    pub upload_speed: u64,
    #[serde(default)]
    pub seeding_secs: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Detail {
    pub name: String,
    pub sub_name: String,
    pub stage: String,
    pub engine: String,
    pub count: (u32, u32),
    pub torrent: Option<TorrentStats>,
}

#[derive(Debug, Default)]
pub struct Progress {
    done: AtomicU64,
    total: AtomicU64,
    speed: AtomicU64,
    goal: AtomicU64,
    detail: Mutex<Detail>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Snapshot {
    pub done: u64,
    pub total: u64,
    pub speed: u64,
    pub detail: Detail,
}

impl Progress {
    pub fn advance(&self, bytes: u64) {
        self.done.fetch_add(bytes, Relaxed);
    }

    pub fn set_done(&self, bytes: u64) {
        self.done.fetch_max(bytes, Relaxed);
    }

    pub fn set_total(&self, bytes: u64) {
        self.total.store(bytes, Relaxed);
    }

    pub fn set_speed(&self, bytes_per_second: u64) {
        self.speed.store(bytes_per_second, Relaxed);
    }

    pub fn set_goal(&self, bytes: u64) {
        self.goal.store(bytes.saturating_add(1), Relaxed);
    }

    #[must_use]
    pub fn outstanding(&self) -> u64 {
        let end = self.goal.load(Relaxed).checked_sub(1).unwrap_or_else(|| self.total.load(Relaxed));
        end.saturating_sub(self.done.load(Relaxed))
    }

    pub fn restart(&self, stage: &str) {
        self.done.store(0, Relaxed);
        self.total.store(0, Relaxed);
        self.speed.store(0, Relaxed);
        self.goal.store(0, Relaxed);
        self.update_detail(|d| {
            d.stage = stage.to_owned();
            d.sub_name.clear();
            d.count = (0, 0);
        });
    }

    pub fn update_detail(&self, change: impl FnOnce(&mut Detail)) {
        change(&mut self.detail.lock().unwrap_or_else(PoisonError::into_inner));
    }

    #[must_use]
    pub fn overcounted(&self) -> bool {
        let total = self.total.load(Relaxed);
        total != 0 && self.done.load(Relaxed) > total
    }

    #[must_use]
    pub fn snapshot(&self) -> Snapshot {
        let total = self.total.load(Relaxed);
        let done = self.done.load(Relaxed);
        Snapshot {
            done: if total == 0 { done } else { done.min(total) },
            total,
            speed: self.speed.load(Relaxed),
            detail: self.detail.lock().unwrap_or_else(PoisonError::into_inner).clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::thread;

    use super::Progress;

    #[test]
    fn done_never_goes_backwards() {
        let progress = Progress::default();
        progress.set_done(500);
        progress.set_done(200);
        assert_eq!(progress.snapshot().done, 500);
        progress.advance(10);
        assert_eq!(progress.snapshot().done, 510);
    }

    #[test]
    fn done_stays_within_total_under_concurrent_writers() {
        let progress = Arc::new(Progress::default());
        progress.set_total(10_000);
        let writers: Vec<_> = (0..8)
            .map(|_| {
                let progress = Arc::clone(&progress);
                thread::spawn(move || (0..2_000).for_each(|_| progress.advance(1)))
            })
            .collect();
        let mut last = 0;
        for _ in 0..1_000 {
            let snapshot = progress.snapshot();
            assert!(snapshot.done <= snapshot.total && snapshot.done >= last);
            last = snapshot.done;
        }
        writers.into_iter().for_each(|w| w.join().expect("writer finishes"));
        assert_eq!(progress.snapshot().done, 10_000);
    }

    #[test]
    fn counting_past_the_total_is_visible() {
        let progress = Progress::default();
        progress.set_total(10);
        progress.advance(10);
        assert!(!progress.overcounted());
        progress.advance(1);
        assert!(progress.overcounted() && progress.snapshot().done == 10);
    }

    #[test]
    fn a_goal_bounds_what_is_outstanding_until_the_next_stage() {
        let progress = Progress::default();
        progress.set_total(100);
        progress.set_done(10);
        assert_eq!(progress.outstanding(), 90);
        progress.set_goal(30);
        assert_eq!(progress.outstanding(), 20);
        progress.set_goal(10);
        assert_eq!(progress.outstanding(), 0);
        progress.restart("next");
        progress.set_total(5);
        assert_eq!(progress.outstanding(), 5);
    }

    #[test]
    fn detail_is_copied_into_the_snapshot() {
        let progress = Progress::default();
        progress.update_detail(|d| d.name = "movie.mkv".into());
        assert_eq!(progress.snapshot().detail.name, "movie.mkv");
    }
}
