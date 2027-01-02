//! Self-update and memory settings; the update server is locked against database writes.

use super::{int, setting, text};
use crate::schema::{Kind, Scope, Sensitivity, SettingSpec};
use crate::task::options::OptionValue;

const RELEASES: &str = "https://github.com/SilentDemonSD/RMLX/releases/latest/download/";

pub(super) fn settings() -> Vec<SettingSpec> {
    vec![
        setting("UPDATE_URL", text(), Some(OptionValue::Str(RELEASES.into())), Scope::Bot, Sensitivity::Locked),
        setting("MEM_BUDGET", int(0), Some(OptionValue::Int(0)), Scope::Bot, Sensitivity::Sudo),
        setting("MEM_DEEP_STATS", Kind::Bool, Some(OptionValue::Bool(false)), Scope::Bot, Sensitivity::Sudo),
    ]
}
