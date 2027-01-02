//! Reads 7z's percent progress into bytes. `Tracker::piece`: bytes to add, taking the total size from 7z's output;
//! `percent`: parses one piece.

#[derive(Debug)]
pub(super) struct Tracker {
    total: u64,
    counted: u64,
}

impl Tracker {
    pub(super) fn new(total: u64) -> Self {
        Self { total, counted: 0 }
    }

    pub(super) fn piece(&mut self, piece: &str) -> Option<u64> {
        if let Some((_, size)) = piece.split_once("Physical Size = ")
            && let Ok(size) = size.trim().parse::<u64>()
        {
            self.total = self.total.max(size);
            return None;
        }
        let percent = percent(piece)?;
        let now = self.total / 100 * percent + self.total % 100 * percent / 100;
        let more = now.saturating_sub(self.counted);
        self.counted = self.counted.max(now);
        Some(more)
    }
}

fn percent(piece: &str) -> Option<u64> {
    let rest = piece.trim_end().strip_suffix('%')?;
    let digits = rest.len() - rest.trim_end_matches(|c: char| c.is_ascii_digit()).len();
    rest[rest.len() - digits..].parse().ok().filter(|&p| p <= 100)
}

#[cfg(test)]
mod tests {
    use super::Tracker;

    #[test]
    fn recorded_progress_gives_bytes() {
        let mut tracker = Tracker::new(1000);
        let recorded =
            ["\u{8}\u{8}  0%", " 3 - a.bin\u{8}\u{8}\u{8} 25%", "Total Physical Size = 2000", " 50%", "100%"];
        let bytes: Vec<_> = recorded.iter().map(|p| tracker.piece(p)).collect();
        assert_eq!(bytes, [Some(0), Some(250), None, Some(750), Some(1000)]);
        assert_eq!(tracker.piece("Everything is Ok"), None);
    }
}
