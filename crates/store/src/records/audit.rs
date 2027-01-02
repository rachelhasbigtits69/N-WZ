//! `AuditEntry`: one append-only audit log record, keyed by zero-padded time and sequence so keys sort by time.

use rmlx_types::{Surface, UserId};
use serde::{Deserialize, Serialize};

use super::Record;
use crate::Collection;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditEntry {
    pub time: u64,
    pub seq: u32,
    pub actor: UserId,
    pub surface: Surface,
    pub action: String,
    pub target: String,
    pub result: String,
}

impl Record for AuditEntry {
    const COLLECTION: Collection = Collection::Audit;
    fn key(&self) -> String {
        format!("{:013}-{:06}", self.time, self.seq)
    }
}
