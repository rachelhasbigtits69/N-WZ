//! Download and upload slots, force flags and promotion order; every change returns the tasks the caller must start,
//! and all limits always hold. `enter`, `leave`, `remove`: move tasks through stages; `step_aside`: gives up a slot but
//! keeps the force flags; `force_start`: skips the queue for `/forcestart`; `promote`: uploads first, FIFO, also after
//! `QUEUE_*` changes.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fmt;
use std::sync::Arc;

use rmlx_types::{Force, OptionValue, Settings, TaskId};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Stage {
    Download,
    Upload,
}

#[derive(Debug, Default)]
struct Line {
    running: HashSet<TaskId>,
    waiting: VecDeque<TaskId>,
}

pub struct Queue {
    settings: Arc<dyn Settings>,
    lines: [Line; 2],
    force: HashMap<TaskId, Force>,
}

pub type Started = Vec<(TaskId, Stage)>;

impl fmt::Debug for Queue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Queue").field("lines", &self.lines).field("force", &self.force).finish_non_exhaustive()
    }
}

impl Queue {
    #[must_use]
    pub fn new(settings: Arc<dyn Settings>) -> Self {
        Self { settings, lines: Default::default(), force: HashMap::new() }
    }

    pub fn enter(&mut self, id: TaskId, stage: Stage, force: Force) -> Started {
        let flags = self.force.entry(id).or_default();
        flags.run |= force.run;
        flags.download |= force.download;
        flags.upload |= force.upload;
        let forced = flags.run || if stage == Stage::Download { flags.download } else { flags.upload };
        if stage == Stage::Upload {
            self.line(Stage::Download).running.remove(&id);
        }
        let mut started = Vec::new();
        if forced {
            self.line(stage).running.insert(id);
            started.push((id, stage));
        } else {
            self.line(stage).waiting.push_back(id);
        }
        started.extend(self.promote());
        started
    }

    pub fn leave(&mut self, id: TaskId, stage: Stage) -> Started {
        if stage == Stage::Download && count(&*self.settings, "QUEUE_ALL") > 0 {
            return Vec::new();
        }
        self.line(stage).running.remove(&id);
        self.promote()
    }

    pub fn remove(&mut self, id: TaskId) -> Started {
        self.force.remove(&id);
        self.step_aside(id)
    }

    pub fn step_aside(&mut self, id: TaskId) -> Started {
        for line in &mut self.lines {
            line.running.remove(&id);
            line.waiting.retain(|w| *w != id);
        }
        self.promote()
    }

    pub fn force_start(&mut self, id: TaskId, only: Option<Stage>) -> Started {
        let Some(flags) = self.force.get_mut(&id) else { return Vec::new() };
        flags.download |= only != Some(Stage::Upload);
        flags.upload |= only != Some(Stage::Download);
        for stage in [Stage::Upload, Stage::Download] {
            if only.is_some_and(|o| o != stage) {
                continue;
            }
            let line = self.line(stage);
            if let Some(at) = line.waiting.iter().position(|w| *w == id) {
                line.waiting.remove(at);
                line.running.insert(id);
                return vec![(id, stage)];
            }
        }
        Vec::new()
    }

    pub fn promote(&mut self) -> Started {
        let mut started = Vec::new();
        for stage in [Stage::Upload, Stage::Download] {
            while self.has_room(stage) {
                let line = self.line(stage);
                let Some(id) = line.waiting.pop_front() else { break };
                line.running.insert(id);
                started.push((id, stage));
            }
        }
        started
    }

    fn has_room(&self, stage: Stage) -> bool {
        let running = |s: Stage| self.lines[s as usize].running.len();
        let all = count(&*self.settings, "QUEUE_ALL");
        let own = count(&*self.settings, if stage == Stage::Download { "QUEUE_DOWNLOAD" } else { "QUEUE_UPLOAD" });
        (all == 0 || running(Stage::Download) + running(Stage::Upload) < all) && (own == 0 || running(stage) < own)
    }

    fn line(&mut self, stage: Stage) -> &mut Line {
        &mut self.lines[stage as usize]
    }
}

pub(crate) fn count(settings: &dyn Settings, key: &str) -> usize {
    match settings.get(key) {
        Some(OptionValue::Int(n)) => usize::try_from(n).unwrap_or(0),
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::Arc;

    use rmlx_types::{Force, OptionValue, Settings, TaskId};

    use super::{Queue, Stage};

    struct Limits(HashMap<&'static str, i64>);

    impl Settings for Limits {
        fn get(&self, key: &str) -> Option<OptionValue> {
            self.0.get(key).copied().map(OptionValue::Int)
        }
    }

    fn queue(limits: &[(&'static str, i64)]) -> Queue {
        Queue::new(Arc::new(Limits(limits.iter().copied().collect())))
    }

    const D: Stage = Stage::Download;
    const U: Stage = Stage::Upload;
    const NOTHING: &[(TaskId, Stage)] = &[];
    const NONE: Force = Force { run: false, download: false, upload: false };

    fn t(id: u64) -> TaskId {
        TaskId(id)
    }

    #[test]
    fn full_slots_queue_the_task() {
        let cases: [(&[(&str, i64)], usize); 4] = [
            (&[], 5),
            (&[("QUEUE_DOWNLOAD", 2)], 2),
            (&[("QUEUE_ALL", 3)], 3),
            (&[("QUEUE_ALL", 3), ("QUEUE_DOWNLOAD", 1)], 1),
        ];
        for (limits, expected) in cases {
            let mut q = queue(limits);
            let started = (1..=5).filter(|&i| q.enter(t(i), D, NONE) == [(t(i), D)]).count();
            assert_eq!(started, expected, "{limits:?}");
        }
    }

    #[test]
    fn uploads_are_promoted_first_then_downloads_in_fifo_order() {
        let mut q = queue(&[("QUEUE_ALL", 1)]);
        assert_eq!(q.enter(t(1), D, NONE), [(t(1), D)]);
        assert_eq!(q.enter(t(2), D, NONE), NOTHING);
        assert_eq!(q.enter(t(3), D, NONE), NOTHING);
        assert_eq!(q.enter(t(1), U, NONE), [(t(1), U)]);
        assert_eq!(q.remove(t(1)), [(t(2), D)]);
        assert_eq!(q.remove(t(2)), [(t(3), D)]);
    }

    #[test]
    fn a_forced_task_that_steps_aside_comes_back_forced() {
        let mut q = queue(&[("QUEUE_DOWNLOAD", 1)]);
        q.enter(t(1), D, NONE);
        q.enter(t(2), D, NONE);
        assert_eq!(q.force_start(t(2), None), [(t(2), D)]);
        q.enter(t(3), D, NONE);
        assert_eq!(q.step_aside(t(2)), NOTHING, "its extra slot goes to nobody");
        assert_eq!(q.enter(t(2), D, NONE), [(t(2), D)]);
        assert_eq!(q.step_aside(t(1)), NOTHING);
        assert_eq!(q.force_start(t(1), None), NOTHING, "forced while it steps aside");
        assert_eq!(q.enter(t(1), D, NONE), [(t(1), D)]);
    }

    #[test]
    fn an_upload_waits_for_an_upload_slot() {
        let mut q = queue(&[("QUEUE_UPLOAD", 1)]);
        q.enter(t(1), D, NONE);
        q.enter(t(2), D, NONE);
        assert_eq!(q.enter(t(1), U, NONE), [(t(1), U)]);
        assert_eq!(q.enter(t(2), U, NONE), NOTHING);
        assert_eq!(q.remove(t(1)), [(t(2), U)]);
    }

    #[test]
    fn a_seeding_task_and_one_in_its_steps_hold_no_slot() {
        let mut q = queue(&[("QUEUE_DOWNLOAD", 1), ("QUEUE_UPLOAD", 1)]);
        q.enter(t(1), D, NONE);
        q.enter(t(2), D, NONE);
        assert_eq!(q.leave(t(1), D), [(t(2), D)]);
        assert_eq!(q.enter(t(1), U, NONE), [(t(1), U)]);
        assert_eq!(q.leave(t(2), D), NOTHING);
        assert_eq!(q.enter(t(2), U, NONE), NOTHING);
        assert_eq!(q.leave(t(1), U), [(t(2), U)]);
        let mut all = queue(&[("QUEUE_ALL", 1)]);
        all.enter(t(1), D, NONE);
        all.enter(t(2), D, NONE);
        assert_eq!(all.leave(t(1), D), NOTHING);
    }

    #[test]
    fn force_flags_skip_the_queue_for_their_stage() {
        let mut q = queue(&[("QUEUE_ALL", 1)]);
        q.enter(t(1), D, NONE);
        let fd = Force { download: true, ..NONE };
        let fu = Force { upload: true, ..NONE };
        let f = Force { run: true, ..NONE };
        assert_eq!(q.enter(t(2), D, fd), [(t(2), D)]);
        assert_eq!(q.enter(t(3), D, fu), NOTHING);
        assert_eq!(q.enter(t(4), D, f), [(t(4), D)]);
        assert_eq!(q.enter(t(2), U, NONE), NOTHING);
        assert_eq!(q.enter(t(4), U, NONE), [(t(4), U)]);
    }

    #[test]
    fn force_start_by_id_starts_a_waiting_task_and_holds_for_its_upload() {
        let mut q = queue(&[("QUEUE_DOWNLOAD", 1), ("QUEUE_UPLOAD", 1)]);
        q.enter(t(1), D, NONE);
        q.enter(t(2), D, NONE);
        assert_eq!(q.force_start(t(2), Some(U)), NOTHING);
        assert_eq!(q.force_start(t(2), None), [(t(2), D)]);
        assert_eq!(q.enter(t(1), U, NONE), [(t(1), U)]);
        assert_eq!(q.enter(t(2), U, NONE), [(t(2), U)]);
        assert_eq!(q.force_start(t(9), None), NOTHING);
    }
}
