//! Web server settings; it listens only when a port or base URL is set.

use super::{int, setting, text};
use crate::schema::{Kind, Scope, Sensitivity, SettingSpec};
use crate::task::options::OptionValue;

pub(super) fn settings() -> Vec<SettingSpec> {
    use Sensitivity::{Locked, Owner, Sudo};
    let list = |key: &str| setting(key, Kind::List(Box::new(text())), None, Scope::Bot, Owner);
    let tuning = |key: &str, default: i64| setting(key, int(1), Some(OptionValue::Int(default)), Scope::Bot, Sudo);
    vec![
        setting("PORT", Kind::Int { min: Some(1), max: Some(65_535) }, None, Scope::Bot, Owner),
        setting("BASE_URL", text(), None, Scope::Bot, Owner),
        setting("STREAM_BASE_URL", text(), None, Scope::Bot, Owner),
        list("TRUSTED_PROXIES"),
        list("CORS_ORIGINS"),
        SettingSpec { secret: true, ..setting("WEB_ACCESS_PASSWORD", text(), None, Scope::Bot, Owner) },
        tuning("STREAM_PIPELINE", 8),
        tuning("STREAM_CHUNK", 1_048_576),
        tuning("STREAM_PER_CLIENT", 6),
        tuning("STREAM_GATE", 96),
        setting("DAEMON_WEB_UI", Kind::Bool, Some(OptionValue::Bool(false)), Scope::Bot, Locked),
        setting("TUNNEL_URL_FILE", text(), Some(OptionValue::Str("data/tunnel_url.txt".into())), Scope::Bot, Locked),
    ]
}
