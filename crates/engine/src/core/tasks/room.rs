//! Disk space a torrent may fill, shared with other running downloads. `Disk::claim`: waits until the taker accepts,
//! releasing its download slot meanwhile; `free`: space left after reserves and others' unwritten bytes; `promised`:
//! those bytes; `may_free`: whether another task will free space.

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use rmlx_types::{EngineHint, Room, State, TaskError, TaskId};

use super::driver::free_space;
use super::table::{Table, Tasks};
use crate::access::gates::kept_space;
use crate::runtime::queue::Stage;

const MARGIN: u64 = 256 << 20;
const LOOKS: u32 = 12;
const RETRY: Duration = if cfg!(test) { Duration::from_millis(20) } else { Duration::from_secs(5) };

pub(super) struct Disk {
    pub(super) tasks: Arc<Tasks>,
    pub(super) id: TaskId,
    pub(super) copies: bool,
}

impl fmt::Debug for Disk {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Disk").field("id", &self.id).field("copies", &self.copies).finish_non_exhaustive()
    }
}

impl Disk {
    async fn disk(&self) -> Result<u64, TaskError> {
        let ctx = self.tasks.lock().live.get(&self.id).map(|l| l.ctx.clone()).ok_or(TaskError::Cancelled)?;
        let free = free_space(ctx.folder.clone()).await;
        Ok(free.saturating_sub(kept_space(&*ctx.settings)).saturating_sub(MARGIN))
    }

    fn left(&self, disk: u64, table: &Table) -> u64 {
        let free = disk.saturating_sub(promised(table, self.id));
        if self.copies { free / 2 } else { free }
    }

    fn show(&self, stage: &str) {
        if let Some(live) = self.tasks.lock().live.get(&self.id) {
            live.ctx.progress.update_detail(|d| d.stage = stage.to_owned());
        }
    }
}

fn promised(table: &Table, but: TaskId) -> u64 {
    let others = table
        .live
        .iter()
        .filter(|(id, l)| **id != but && l.state == State::Downloading && l.spec.engine != EngineHint::Clone);
    others.map(|(_, l)| l.ctx.progress.outstanding()).fold(0, u64::saturating_add)
}

fn may_free(table: &Table, but: TaskId) -> bool {
    table.live.iter().any(|(id, l)| {
        *id != but
            && match l.state {
                State::Downloading => l.ctx.progress.snapshot().total == 0 || l.ctx.progress.outstanding() > 0,
                State::Processing(_) | State::QueuedUpload | State::Uploading => true,
                _ => false,
            }
    })
}

#[async_trait]
impl Room for Disk {
    async fn claim(&self, take: &mut (dyn FnMut(u64) -> bool + Send)) -> Result<Option<u64>, TaskError> {
        let mut looks = 0;
        loop {
            let disk = self.disk().await?;
            {
                let table = self.tasks.lock();
                let free = self.left(disk, &table);
                if take(free) {
                    return Ok(None);
                }
                looks = if may_free(&table, self.id) { 0 } else { looks + 1 };
                if looks == LOOKS {
                    return Ok(Some(free));
                }
            }
            self.show("torrent.waiting");
            self.tasks.release(self.id);
            tokio::time::sleep(RETRY).await;
            self.tasks.slot(self.id, Stage::Download).await?;
            self.show("");
        }
    }

    async fn free(&self) -> u64 {
        match self.disk().await {
            Ok(disk) => self.left(disk, &self.tasks.lock()),
            Err(_) => 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use rmlx_types::{Room, Source, TaskSpec};

    use super::{Disk, may_free, promised};
    use crate::core::tests::{USER, actor, downloading, setup, spec};

    #[tokio::test]
    async fn a_task_leaves_room_for_the_others_and_waits_while_they_may_free_some() {
        let s = setup().await;
        let big = TaskSpec { source: Source::Magnet("big".into()), ..spec(USER) };
        let other = s.core.submit(&actor(USER), None, big).await.unwrap();
        let id = s.core.submit(&actor(USER), None, spec(USER)).await.unwrap();
        downloading(&s, 2).await;
        let tasks = &s.core.tasks;
        let room = |copies| Disk { tasks: Arc::clone(tasks), id, copies };
        let own = tasks.lock().live[&id].ctx.progress.clone();
        own.set_total(1 << 40);
        own.set_goal(0);
        {
            let table = tasks.lock();
            assert_eq!(promised(&table, id), 2 << 30);
            assert_eq!(room(false).left(3 << 30, &table), 1 << 30);
            assert_eq!(room(true).left(3 << 30, &table), 1 << 29);
            assert_eq!(promised(&table, other), 0, "a waiting task claims nothing");
            assert!(may_free(&table, id) && !may_free(&table, other));
        }
        let cancel = tasks.lock().live[&other].ctx.cancel.clone();
        let mut looks = 0;
        let disk = room(false);
        let mut take = |_| {
            looks += 1;
            if looks == 5 {
                cancel.cancel();
            }
            false
        };
        let claimed = disk.claim(&mut take);
        let free = tokio::time::timeout(std::time::Duration::from_secs(10), claimed).await.unwrap().unwrap();
        assert!(free.is_some(), "nothing is left that could free any");
        assert!(looks > 5);
    }
}
