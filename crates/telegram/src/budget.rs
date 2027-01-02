//! Memory budget for transfer chunk buffers. `Budget`: a semaphore counted in KiB; `reserve`: holds bytes until
//! dropped, an over-large request runs alone; `sized`: budget from setting or container limit. Hold one reservation at
//! a time, or it can deadlock.

use tokio::sync::{Semaphore, SemaphorePermit};

const KIB: u64 = 1 << 10;
const MIB: u64 = 1 << 20;
const MIN_BUDGET: u64 = 48 * MIB;
const MAX_BUDGET: u64 = 512 * MIB;

#[derive(Debug)]
pub struct Budget {
    kib: u32,
    semaphore: Semaphore,
}

impl Budget {
    #[must_use]
    pub fn new(limit_bytes: u64) -> Self {
        let kib = (limit_bytes / KIB).clamp(1, u32::MAX as u64) as u32;
        Self { kib, semaphore: Semaphore::new(kib as usize) }
    }

    pub async fn reserve(&self, bytes: u64) -> Reserved<'_> {
        let units = bytes.min(self.limit()).div_ceil(KIB) as u32;
        Reserved(self.semaphore.acquire_many(units).await.ok())
    }

    #[must_use]
    pub fn used(&self) -> u64 {
        (self.kib as usize - self.semaphore.available_permits()) as u64 * KIB
    }

    #[must_use]
    pub fn limit(&self) -> u64 {
        u64::from(self.kib) * KIB
    }

    #[must_use]
    pub fn sized(configured_mib: i64, container_limit: Option<u64>) -> u64 {
        if let Ok(mib) = u64::try_from(configured_mib)
            && mib > 0
        {
            return mib.saturating_mul(MIB);
        }
        let share = container_limit.unwrap_or(u64::MAX).saturating_mul(15) / 100;
        share.clamp(MIN_BUDGET, MAX_BUDGET)
    }
}

#[allow(dead_code, reason = "held for its Drop: the permit releases the reservation")]
#[derive(Debug)]
pub struct Reserved<'a>(Option<SemaphorePermit<'a>>);

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::Duration;

    use super::{Budget, MAX_BUDGET, MIB, MIN_BUDGET};

    const CHUNK: u64 = 512 << 10;

    #[tokio::test(start_paused = true)]
    async fn a_reservation_waits_for_a_release_and_an_over_large_one_runs_alone() {
        let budget = Budget::new(MIB);
        let first = budget.reserve(CHUNK).await;
        let second = budget.reserve(CHUNK).await;
        assert_eq!(budget.used(), budget.limit());
        let mut third = std::pin::pin!(budget.reserve(CHUNK));
        assert!(tokio::time::timeout(Duration::from_secs(1), third.as_mut()).await.is_err());
        drop(second);
        let third = tokio::time::timeout(Duration::from_secs(1), third.as_mut()).await.unwrap();
        assert_eq!(budget.used(), budget.limit());
        drop((first, third));
        assert_eq!(budget.used(), 0);
        let held = budget.reserve(2 * MIB).await;
        assert_eq!(budget.used(), budget.limit());
        assert_eq!(budget.limit(), MIB);
        drop(held);
    }

    #[tokio::test]
    async fn eight_tasks_share_a_budget_smaller_than_two_chunks() {
        let budget = Arc::new(Budget::new(100 * 1024));
        let max = Arc::new(AtomicU64::new(0));
        let mut tasks = Vec::new();
        for _ in 0..8 {
            let (budget, max) = (Arc::clone(&budget), Arc::clone(&max));
            tasks.push(tokio::spawn(async move {
                for _ in 0..20 {
                    let held = budget.reserve(CHUNK).await;
                    max.fetch_max(budget.used(), Ordering::Relaxed);
                    drop(held);
                }
            }));
        }
        for task in tasks {
            task.await.unwrap();
        }
        assert!(max.load(Ordering::Relaxed) <= budget.limit());
        assert_eq!(budget.used(), 0);
    }

    #[test]
    fn sized_takes_the_setting_else_a_share_of_the_container() {
        assert_eq!(Budget::sized(256, Some(0)), 256 * MIB);
        assert_eq!(Budget::sized(0, Some(10 * MIB)), MIN_BUDGET);
        assert_eq!(Budget::sized(0, Some(1024 * MIB)), 161_061_273);
        assert_eq!(Budget::sized(0, None), MAX_BUDGET);
    }
}
