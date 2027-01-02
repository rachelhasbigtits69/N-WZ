//! Turns ffmpeg's `-progress` lines into bytes done. `Meter`: the input's duration and size; `Tracker::line`: the new
//! byte count, preferring time over duration when the size is known; `seconds`: parses `HH:MM:SS`.

use std::time::Duration;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Meter {
    pub duration: Option<Duration>,
    pub size: Option<u64>,
}

#[derive(Debug, Default)]
pub(super) struct Tracker {
    meter: Meter,
    done: u64,
}

impl Tracker {
    pub(super) fn new(meter: Meter) -> Self {
        Self { meter, done: 0 }
    }

    pub(super) fn line(&mut self, line: &str) -> Option<u64> {
        let (key, value) = line.trim().split_once('=')?;
        if value == "N/A" {
            return None;
        }
        match key {
            "total_size" => self.done = value.parse().ok()?,
            "out_time" => {
                let (size, total) = (self.meter.size?, self.meter.duration?.as_secs_f64());
                let share = seconds(value)? / total;
                if !share.is_finite() || share <= 0.0 {
                    return None;
                }
                self.done = (size as f64 * share.min(1.0)) as u64;
            }
            _ => return None,
        }
        Some(self.done)
    }
}

fn seconds(value: &str) -> Option<f64> {
    let mut total = 0.0;
    for part in value.split(':') {
        total = total * 60.0 + part.parse::<f64>().ok()?;
    }
    Some(total)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::{Meter, Tracker};

    const RECORDED: &str = "frame=50\nfps=0.00\nstream_0_0_q=-1.0\nbitrate=N/A\ntotal_size=262144\n\
        out_time_us=2500000\nout_time_ms=2500000\nout_time=00:00:02.500000\ndup_frames=0\nspeed=5.0x\n\
        progress=continue\ntotal_size=524288\nout_time=N/A\nout_time=00:00:05.000000\nprogress=end\n";

    fn run(meter: Meter) -> Vec<u64> {
        let mut tracker = Tracker::new(meter);
        RECORDED.lines().filter_map(|line| tracker.line(line)).collect()
    }

    #[test]
    fn done_follows_written_bytes_or_the_known_size() {
        assert_eq!(run(Meter::default()), [262_144, 524_288]);
        let known = Meter { duration: Some(Duration::from_secs(10)), size: Some(1_000_000) };
        assert_eq!(run(known), [262_144, 250_000, 524_288, 500_000]);
    }
}
