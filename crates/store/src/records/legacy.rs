//! `Legacy`: imported WZML-X data not yet mapped, kept as canonical Extended JSON text so binary stays bytes and `$`
//! or `.` never become MongoDB field names.

use serde::{Deserialize, Serialize};

use super::Record;
use crate::Collection;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Legacy {
    pub source: String,
    pub id: String,
    pub keys: String,
}

impl Record for Legacy {
    const COLLECTION: Collection = Collection::Legacy;
    fn key(&self) -> String {
        format!("{}/{}", self.source, self.id)
    }
}
