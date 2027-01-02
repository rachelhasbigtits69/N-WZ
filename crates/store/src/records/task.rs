//! `StoredTask`: an unfinished task, written at shutdown and reported on start; `paid`: its bytes already counted
//! towards the daily limits; `sent`: what a torrent larger than the disk has uploaded already.

use rmlx_types::{Sent, State, TaskId, TaskSpec};
use serde::{Deserialize, Serialize};

use super::Record;
use crate::Collection;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StoredTask {
    pub id: TaskId,
    pub spec: TaskSpec,
    pub state: State,
    #[serde(default)]
    pub paid: u64,
    #[serde(default)]
    pub sent: Option<Sent>,
}

impl Record for StoredTask {
    const COLLECTION: Collection = Collection::Tasks;
    fn key(&self) -> String {
        self.id.to_string()
    }
}
