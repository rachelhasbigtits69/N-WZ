//! The one table of which token scope each API operation needs. `Op`: the operations; `needs`: the required scope;
//! `covers`: `Admin` covers all, others cover `Read` and themselves; `allows`, `require`: the checks routes run before
//! reading a body or calling the core.

use axum::http::StatusCode;
use rmlx_types::TokenScope;

use super::{ApiError, ApiResult};
use crate::auth::Bearer;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    ListTasks,
    ListAllTasks,
    Submit,
    Cancel,
    Force,
    OthersTasks,
    Answer,
    UserSettingsRead,
    UserSettingsWrite,
    BotSettingsRead,
    BotSettingsWrite,
    Plugins,
    Audit,
    Events,
    PromptEvents,
}

#[must_use]
pub const fn needs(op: Op) -> TokenScope {
    match op {
        Op::ListTasks | Op::UserSettingsRead | Op::Events => TokenScope::Read,
        Op::Submit | Op::Cancel | Op::Force | Op::Answer | Op::PromptEvents => TokenScope::Tasks,
        Op::ListAllTasks | Op::OthersTasks | Op::BotSettingsRead | Op::BotSettingsWrite | Op::Plugins | Op::Audit => {
            TokenScope::Admin
        }
        Op::UserSettingsWrite => TokenScope::Settings,
    }
}

#[must_use]
pub const fn covers(have: TokenScope, need: TokenScope) -> bool {
    use TokenScope::{Admin, Read, Settings, Tasks};
    match (have, need) {
        (Admin, _) => true,
        (_, Read) => true,
        (_, Admin) => false,
        (Read, Tasks | Settings) => false,
        (Tasks, Tasks) | (Settings, Settings) => true,
        (Tasks, Settings) | (Settings, Tasks) => false,
    }
}

#[must_use]
pub fn allows(scope: TokenScope, op: Op) -> bool {
    covers(scope, needs(op))
}

pub fn require(bearer: &Bearer, op: Op) -> ApiResult<()> {
    if allows(bearer.scope, op) { Ok(()) } else { Err(ApiError(StatusCode::FORBIDDEN, "web_api.scope".to_owned())) }
}
