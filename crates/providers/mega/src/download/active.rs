//! Allows one download per MEGA link at a time. `Active::reserve`: holds a link until the `Reservation` drops; links
//! carry their keys, so they stay in memory and `Debug` never prints them.

use std::collections::HashSet;
use std::sync::{Mutex, PoisonError};

use rmlx_types::TaskError;

#[derive(Default)]
pub(crate) struct Active(Mutex<HashSet<String>>);

impl std::fmt::Debug for Active {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Active")
    }
}

impl std::fmt::Debug for Reservation<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Reservation")
    }
}

pub(crate) struct Reservation<'a> {
    links: &'a Mutex<HashSet<String>>,
    link: String,
}

impl Active {
    pub(crate) fn reserve(&self, link: &str) -> Result<Reservation<'_>, TaskError> {
        let mut links = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if links.contains(link) {
            return Err(TaskError::failed("tg_mega.already", "link already downloading"));
        }
        links.insert(link.to_owned());
        Ok(Reservation { links: &self.0, link: link.to_owned() })
    }
}

impl Drop for Reservation<'_> {
    fn drop(&mut self) {
        let mut links = self.links.lock().unwrap_or_else(PoisonError::into_inner);
        links.remove(&self.link);
    }
}

#[cfg(test)]
mod tests {
    use rmlx_types::TaskError;

    use super::Active;

    #[test]
    fn a_link_downloads_once_at_a_time() {
        let active = Active::default();
        let a = active.reserve("https://mega.nz/file/a#key");
        assert!(a.is_ok());
        let err = active.reserve("https://mega.nz/file/a#key").unwrap_err();
        assert!(
            matches!(&err, TaskError::Failed { key, detail, .. } if key == "tg_mega.already" && !detail.contains('#')),
            "{err:?}"
        );
        assert!(active.reserve("https://mega.nz/file/b#key").is_ok());
        drop(a);
        assert!(active.reserve("https://mega.nz/file/a#key").is_ok());
    }
}
