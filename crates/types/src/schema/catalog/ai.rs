//! AI settings; the server address is locked so a database write cannot redirect the owner's key, stored only sealed.

use super::{choice, int, setting, text};
use crate::schema::{Kind, Scope, Sensitivity, SettingSpec};
use crate::task::options::OptionValue;

pub(super) fn settings() -> Vec<SettingSpec> {
    use Sensitivity::{Locked, Owner, Sudo};
    let off = |key: &str, scope: Scope| setting(key, Kind::Bool, Some(OptionValue::Bool(false)), scope, Sudo);
    vec![
        setting(
            "AI_PROVIDER",
            choice(&["", "claude", "openai-compat"]),
            Some(OptionValue::Str("".into())),
            Scope::Bot,
            Owner,
        ),
        setting("AI_BASE_URL", text(), None, Scope::Bot, Locked),
        setting("AI_MODEL", text(), Some(OptionValue::Str("claude-opus-5-5".into())), Scope::Bot, Owner),
        setting("AI_FAST_MODEL", text(), Some(OptionValue::Str("claude-haiku-5-5".into())), Scope::Bot, Owner),
        SettingSpec { secret: true, ..setting("AI_API_KEY", text(), None, Scope::User, Owner) },
        off("AI_ENABLED", Scope::User),
        off("AI_CHAT", Scope::Bot),
        off("AI_AUTO_RUN", Scope::User),
        off("AI_CLEAN_NAMES", Scope::User),
        setting("AI_USER_DAILY_TOKENS", int(1000), Some(OptionValue::Int(100_000)), Scope::Bot, Sudo),
        setting("AI_BOT_DAILY_TOKENS", int(1000), Some(OptionValue::Int(1_000_000)), Scope::Bot, Owner),
        setting("ENABLE_MCP", Kind::Bool, Some(OptionValue::Bool(false)), Scope::Bot, Owner),
    ]
}
