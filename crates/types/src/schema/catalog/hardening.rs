//! Hardening settings: how long the audit log is kept.

use super::{int, setting};
use crate::schema::{Scope, Sensitivity, SettingSpec};
use crate::task::options::OptionValue;

pub(super) fn settings() -> Vec<SettingSpec> {
    vec![setting("AUDIT_KEEP_DAYS", int(1), Some(OptionValue::Int(90)), Scope::Bot, Sensitivity::Owner)]
}
