//! Pausing download daemons during CPU-heavy jobs. `Pause`: a pausable daemon; `register`; `hold`: pauses named
//! services, returning a `Guard` that resumes on drop; `throttled`, `low_end`: decide from setting and hardware.

use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, LazyLock, Mutex, OnceLock, PoisonError};
use std::time::Duration;

use async_trait::async_trait;

use crate::cpu::{memory_limit, usable};

#[async_trait]
pub trait Pause: Send + Sync {
    async fn pause(&self);
    async fn resume(&self);
}

static SERVICES: LazyLock<Mutex<HashMap<&'static str, Arc<dyn Pause>>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
static LOW_END: OnceLock<bool> = OnceLock::new();
const ANSWER: Duration = Duration::from_secs(10);

pub fn register(service: &'static str, pause: Arc<dyn Pause>) {
    SERVICES.lock().unwrap_or_else(PoisonError::into_inner).insert(service, pause);
}

#[must_use]
pub fn throttled(setting: Option<&str>) -> bool {
    match setting {
        Some("always") => true,
        Some("never") => false,
        _ => low_end(),
    }
}

#[must_use]
pub fn low_end() -> bool {
    *LOW_END.get_or_init(|| is_low_end(usable(), memory_limit().unwrap_or_else(machine_memory)))
}

pub(crate) fn machine_memory() -> u64 {
    match sysinfo::System::new() {
        Ok(mut system) => {
            system.refresh_memory();
            system.total_memory()
        }
        Err(_) => 0,
    }
}

fn is_low_end(cpus: usize, memory: u64) -> bool {
    cpus <= 2 || memory <= 1536 << 20
}

pub struct Guard(Vec<Arc<dyn Pause>>);

impl fmt::Debug for Guard {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Guard").field("paused", &self.0.len()).finish()
    }
}

pub async fn hold(services: &[&'static str], throttled: bool) -> Guard {
    if !throttled {
        return Guard(Vec::new());
    }
    let services: Vec<_> = {
        let registry = SERVICES.lock().unwrap_or_else(PoisonError::into_inner);
        services.iter().filter_map(|service| registry.get(service).cloned()).collect()
    };
    let mut guard = Guard(Vec::new());
    for pause in services {
        guard.0.push(Arc::clone(&pause));
        let _ = tokio::time::timeout(ANSWER, pause.pause()).await;
    }
    guard
}

impl Drop for Guard {
    fn drop(&mut self) {
        let paused = std::mem::take(&mut self.0);
        if !paused.is_empty() && tokio::runtime::Handle::try_current().is_ok() {
            tokio::spawn(async move {
                for pause in &paused {
                    let _ = tokio::time::timeout(ANSWER, pause.resume()).await;
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex, PoisonError};

    use async_trait::async_trait;

    use super::{Pause, hold, is_low_end, throttled};

    struct Fake(Arc<Mutex<Vec<&'static str>>>);

    #[async_trait]
    impl Pause for Fake {
        async fn pause(&self) {
            self.0.lock().unwrap_or_else(PoisonError::into_inner).push("pause");
        }

        async fn resume(&self) {
            self.0.lock().unwrap_or_else(PoisonError::into_inner).push("resume");
        }
    }

    fn fake(name: &'static str) -> Arc<Mutex<Vec<&'static str>>> {
        let log = Arc::new(Mutex::new(Vec::new()));
        super::register(name, Arc::new(Fake(Arc::clone(&log))));
        log
    }

    #[tokio::test]
    async fn held_services_pause_and_resume_on_drop() {
        let log = fake("fake-a");
        let guard = hold(&["fake-a", "missing"], true).await;
        assert_eq!(*log.lock().unwrap(), ["pause"]);
        drop(guard);
        for _ in 0..1000 {
            if log.lock().unwrap().len() == 2 {
                break;
            }
            tokio::task::yield_now().await;
        }
        assert_eq!(*log.lock().unwrap(), ["pause", "resume"]);
    }

    #[tokio::test]
    async fn never_throttled_never_pauses() {
        let log = fake("fake-b");
        let guard = hold(&["fake-b"], false).await;
        assert!(log.lock().unwrap().is_empty());
        drop(guard);
        for _ in 0..100 {
            tokio::task::yield_now().await;
        }
        assert!(log.lock().unwrap().is_empty());
    }

    #[test]
    fn the_setting_and_the_low_end_rule() {
        assert!(throttled(Some("always")));
        assert!(!throttled(Some("never")));
        assert!(is_low_end(2, 8 << 30));
        assert!(is_low_end(8, 1536 << 20));
        assert!(!is_low_end(4, 4 << 30));
    }
}
