//! Adds yt-dlp's progress lines across every file it downloads, so the count never goes back. `Tally::line`: reads a
//! stdout line, `false` if it isn't progress.

use serde_json::Value;

pub(crate) const MARK: &str = "[rmlx-progress] ";

#[derive(Debug, Default)]
pub(crate) struct Tally {
    pub done: u64,
    pub seen: u64,
    pub speed: u64,
    finished: u64,
    last: u64,
}

impl Tally {
    pub fn line(&mut self, line: &str) -> bool {
        let Some(Ok(Value::Object(p))) = line.strip_prefix(MARK).map(serde_json::from_str::<Value>) else {
            return false;
        };
        let bytes = |key: &str| p.get(key).and_then(Value::as_f64).map_or(0, |n| n.max(0.0) as u64);
        let downloaded = bytes("downloaded_bytes");
        let total = match bytes("total_bytes") {
            0 => bytes("total_bytes_estimate"),
            total => total,
        };
        if downloaded < self.last {
            self.last = 0;
        }
        self.done += downloaded - self.last;
        self.last = downloaded;
        self.speed = bytes("speed");
        self.seen = self.finished + total.max(downloaded);
        if p.get("status").and_then(Value::as_str) == Some("finished") {
            self.finished = self.seen;
            self.last = 0;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::{MARK, Tally};

    fn feed(tally: &mut Tally, lines: &[&str]) {
        for line in lines {
            tally.line(&format!("{MARK}{line}"));
        }
    }

    #[test]
    fn each_pass_and_item_adds_up() {
        let mut tally = Tally::default();
        assert!(!tally.line("[download] Destination: a.mp4"));
        feed(
            &mut tally,
            &[
                r#"{"status": "downloading", "downloaded_bytes": 40, "total_bytes": 100, "speed": 8.5}"#,
                r#"{"status": "downloading", "downloaded_bytes": 100, "total_bytes": 100}"#,
                r#"{"status": "finished", "downloaded_bytes": 100, "total_bytes": 100}"#,
                r#"{"status": "downloading", "downloaded_bytes": 10, "total_bytes_estimate": 50.5}"#,
            ],
        );
        assert_eq!((tally.done, tally.seen), (110, 150));
        feed(&mut tally, &[r#"{"status": "finished", "downloaded_bytes": 50, "total_bytes": 50}"#]);
        feed(&mut tally, &[r#"{"status": "downloading", "downloaded_bytes": 5, "speed": 2}"#]);
        assert_eq!((tally.done, tally.seen, tally.speed), (155, 155, 2));
    }
}
