//! Helpers for the download retry loop. `delay`: exponential backoff; `complete_enough`: whether an incomplete error
//! is within tolerance, never for unknown sizes; `local_size`: bytes on disk, not following links.

use std::path::Path;
use std::time::Duration;

pub(crate) const ATTEMPTS: u32 = 5;

pub(crate) fn delay(attempt: u32) -> Duration {
    Duration::from_secs(1 << attempt)
}

pub(crate) fn complete_enough(expected: u64, local: u64) -> bool {
    expected > 0 && expected.saturating_sub(local) <= (2 * 1024 * 1024).max(expected / 1000)
}

pub(crate) fn local_size(path: &Path) -> u64 {
    let Ok(meta) = std::fs::symlink_metadata(path) else { return 0 };
    if meta.is_dir() {
        let Ok(files) = rmlx_tools::files::walk(path) else { return 0 };
        files.iter().filter_map(|f| std::fs::metadata(f).ok()).map(|m| m.len()).sum()
    } else if meta.is_file() {
        meta.len()
    } else {
        0
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::{complete_enough, delay};

    #[test]
    fn incomplete_downloads_within_tolerance_count_as_complete() {
        let gib = 1024 * 1024 * 1024;
        let mib = 1024 * 1024;
        assert!(complete_enough(10 * gib, 10 * gib - 10 * mib));
        assert!(!complete_enough(10 * gib, 10 * gib - 11 * mib));
        assert!(complete_enough(mib, 0));
        assert!(!complete_enough(100 * mib, 97 * mib));
        assert!(complete_enough(100 * mib, 98 * mib));
        assert!(!complete_enough(0, 0));
        assert_eq!(delay(0), Duration::from_secs(1));
        assert_eq!(delay(4), Duration::from_secs(16));
    }
}
