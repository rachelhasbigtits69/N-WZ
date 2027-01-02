//! Allows one live download per Telegram file. `Busy::hold`: claims a `file_unique_id`, `None` if taken; `Held`: frees
//! it on drop, however the download ends.

use std::collections::HashSet;
use std::sync::{Arc, Mutex, PoisonError};

#[derive(Debug, Clone, Default)]
pub(super) struct Busy(Arc<Mutex<HashSet<String>>>);

#[derive(Debug)]
pub(super) struct Held {
    busy: Busy,
    id: String,
}

impl Busy {
    pub(super) fn hold(&self, id: &str) -> Option<Held> {
        self.lock().insert(id.to_owned()).then(|| Held { busy: self.clone(), id: id.to_owned() })
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashSet<String>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        self.busy.lock().remove(&self.id);
    }
}

#[cfg(test)]
mod tests {
    use super::Busy;

    #[test]
    fn a_file_is_free_again_once_its_download_ends() {
        let busy = Busy::default();
        let first = busy.hold("AgADAQAH");
        assert!(first.is_some() && busy.hold("AgADAQAH").is_none() && busy.hold("other").is_some());
        drop(first);
        assert!(busy.hold("AgADAQAH").is_some());
    }
}
