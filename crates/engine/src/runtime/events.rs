//! The broadcast event channel with `TaskChanged` merging; sending never waits, slow receivers get `Lagged`. `emit`:
//! sends or queues an event; `tick`: flushes one change per task; `queued`: events some receiver hasn't read;
//! `crowded`: channel over half unread. A task's end is sent under the tick's lock, so no change follows it.

use std::collections::BTreeSet;
use std::mem;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use rmlx_types::{Event, TaskId};
use tokio::sync::broadcast;

#[derive(Debug)]
pub struct Events {
    sender: broadcast::Sender<Arc<Event>>,
    changed: Mutex<BTreeSet<TaskId>>,
    capacity: usize,
}

impl Events {
    #[must_use]
    pub fn new(capacity: usize) -> Self {
        Self { sender: broadcast::channel(capacity).0, changed: Mutex::default(), capacity }
    }

    #[must_use]
    pub fn subscribe(&self) -> broadcast::Receiver<Arc<Event>> {
        self.sender.subscribe()
    }

    #[must_use]
    pub fn queued(&self) -> usize {
        self.sender.len()
    }

    #[must_use]
    pub const fn capacity(&self) -> usize {
        self.capacity
    }

    #[must_use]
    pub fn crowded(&self) -> bool {
        self.queued() > self.capacity / 2
    }

    pub fn emit(&self, event: Event) {
        match event {
            Event::TaskChanged(id) => {
                self.changed().insert(id);
            }
            Event::TaskDone { task: id, .. } | Event::TaskCancelled(id) | Event::TaskFailed { task: id, .. } => {
                let mut changed = self.changed();
                changed.remove(&id);
                self.send(event);
            }
            _ => self.send(event),
        }
    }

    pub fn tick(&self) {
        let mut changed = self.changed();
        for id in mem::take(&mut *changed) {
            self.send(Event::TaskChanged(id));
        }
    }

    fn changed(&self) -> MutexGuard<'_, BTreeSet<TaskId>> {
        self.changed.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn send(&self, event: Event) {
        self.sender.send(Arc::new(event)).ok();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Barrier};
    use std::thread;

    use rmlx_types::{Event, TaskId, Uploaded};
    use tokio::sync::broadcast::error::TryRecvError;

    use super::Events;

    fn next(rx: &mut tokio::sync::broadcast::Receiver<Arc<Event>>) -> Result<Event, TryRecvError> {
        rx.try_recv().map(|e| (*e).clone())
    }

    #[test]
    fn ten_updates_in_one_tick_produce_one_task_changed() {
        let events = Events::new(16);
        let mut rx = events.subscribe();
        for _ in 0..10 {
            events.emit(Event::TaskChanged(TaskId(1)));
        }
        events.emit(Event::TaskChanged(TaskId(2)));
        assert_eq!(next(&mut rx), Err(TryRecvError::Empty));
        events.tick();
        assert_eq!(next(&mut rx), Ok(Event::TaskChanged(TaskId(1))));
        assert_eq!(next(&mut rx), Ok(Event::TaskChanged(TaskId(2))));
        events.tick();
        assert_eq!(next(&mut rx), Err(TryRecvError::Empty));
    }

    #[test]
    fn other_events_go_out_at_once_and_an_ended_task_drops_its_change() {
        let events = Events::new(16);
        let mut rx = events.subscribe();
        events.emit(Event::TaskChanged(TaskId(1)));
        let done = Event::TaskDone { task: TaskId(1), uploaded: Uploaded::default(), seeding_stopped: None };
        events.emit(done.clone());
        assert_eq!(next(&mut rx), Ok(done));
        events.tick();
        assert_eq!(next(&mut rx), Err(TryRecvError::Empty));
    }

    #[test]
    fn a_tick_racing_a_task_end_never_sends_task_changed_after_it() {
        for _ in 0..2_000 {
            let events = Arc::new(Events::new(16));
            let mut rx = events.subscribe();
            events.emit(Event::TaskChanged(TaskId(1)));
            let barrier = Arc::new(Barrier::new(2));
            let ticker = {
                let (events, barrier) = (Arc::clone(&events), Arc::clone(&barrier));
                thread::spawn(move || {
                    barrier.wait();
                    events.tick();
                })
            };
            barrier.wait();
            events.emit(Event::TaskDone { task: TaskId(1), uploaded: Uploaded::default(), seeding_stopped: None });
            ticker.join().unwrap();
            let seen: Vec<_> = std::iter::from_fn(|| next(&mut rx).ok()).collect();
            assert!(matches!(seen.last(), Some(Event::TaskDone { .. })), "{seen:?}");
        }
    }

    #[test]
    fn a_slow_receiver_gets_lagged_and_the_sender_never_blocks() {
        let events = Events::new(4);
        let mut slow = events.subscribe();
        for i in 0..100 {
            events.emit(Event::TaskAdded(TaskId(i)));
        }
        assert_eq!(next(&mut slow), Err(TryRecvError::Lagged(96)));
        assert_eq!(next(&mut slow), Ok(Event::TaskAdded(TaskId(96))));
    }

    #[test]
    fn emitting_with_no_receiver_is_fine() {
        Events::new(1).emit(Event::PluginsChanged);
    }
}
