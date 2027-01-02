//! Upload progress that never goes backwards. `Meter`: a restarted file counts only past its maximum; `next_file`,
//! `reach`.

use std::time::Instant;

use rmlx_types::Progress;

pub(crate) struct Meter<'a> {
    progress: &'a Progress,
    start: Instant,
    pub counted: u64,
}

impl<'a> Meter<'a> {
    pub fn new(progress: &'a Progress) -> Self {
        Self { progress, start: Instant::now(), counted: 0 }
    }

    pub fn next_file(&mut self) {
        self.counted = 0;
    }

    pub fn reach(&mut self, bytes: u64) {
        if bytes > self.counted {
            self.progress.advance(bytes - self.counted);
            self.counted = bytes;
        }
        let secs = self.start.elapsed().as_secs_f64();
        if secs > 0.0 {
            #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, clippy::cast_precision_loss)]
            self.progress.set_speed((self.progress.snapshot().done as f64 / secs) as u64);
        }
    }
}
