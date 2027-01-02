//! Caller identity types. `Actor`: who is calling, carrying no role so the engine rechecks every call; `Surface`:
//! where from, for the audit log; `TokenScope`: API token limits, never stronger than its user.

use serde::{Deserialize, Serialize};

use crate::ids::UserId;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Actor {
    pub user: UserId,
    pub surface: Surface,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Surface {
    Telegram,
    Web,
    Api,
    Ai,
    Plugin,
    Rss,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TokenScope {
    Read,
    Tasks,
    Settings,
    Admin,
}
