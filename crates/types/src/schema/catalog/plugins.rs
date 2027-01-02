//! Plugin system settings; the GitHub token is sent only to the GitHub API.

use super::{setting, text};
use crate::schema::{Kind, Scope, Sensitivity, SettingSpec};
use crate::task::options::OptionValue;

pub(super) fn settings() -> Vec<SettingSpec> {
    let owner = |key: &str, kind, default| setting(key, kind, default, Scope::Bot, Sensitivity::Owner);
    vec![
        owner("DISABLE_PLUGINS", Kind::Bool, Some(OptionValue::Bool(false))),
        owner("PLUGIN_INDEXES", Kind::List(Box::new(text())), None),
        SettingSpec { secret: true, ..owner("PLUGIN_GITHUB_TOKEN", text(), None) },
    ]
}
