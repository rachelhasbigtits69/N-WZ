//! What a user has used of the daily limits. `Usage`: tasks and bytes of one local day, keyed by user, and when the
//! user last added a task.

use rmlx_types::UserId;
use serde::{Deserialize, Serialize};

use super::Record;
use crate::Collection;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    pub user: UserId,
    pub day: String,
    pub tasks: u64,
    pub mirrored: u64,
    pub leeched: u64,
    pub last: u64,
}

impl Record for Usage {
    const COLLECTION: Collection = Collection::Usage;
    fn key(&self) -> String {
        self.user.0.to_string()
    }
}
