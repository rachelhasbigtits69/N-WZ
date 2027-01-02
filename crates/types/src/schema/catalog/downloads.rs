//! Download settings: torrent stall time, allowlisted daemon options, chats the bot-wide session may read, and upload
//! chats.

use super::{choice, int, setting, text};
use crate::schema::{Kind, PyShape, Scope, Sensitivity, SettingSpec};
use crate::task::options::OptionValue;

pub(super) fn settings() -> Vec<SettingSpec> {
    use Scope::{Bot, User};
    use Sensitivity::{Owner, Sudo};
    let int_of =
        |key: &str, min, default, scope, who| setting(key, int(min), Some(OptionValue::Int(default)), scope, who);
    let flag = |key: &str, default, scope, who| setting(key, Kind::Bool, Some(OptionValue::Bool(default)), scope, who);
    vec![
        int_of("TORRENT_TIMEOUT", 0, 0, Bot, Sudo),
        setting("YT_DLP_OPTIONS", Kind::Python(PyShape::Dict), None, User, Sudo),
        flag("USE_DEFAULT_COOKIE", false, User, Sudo),
        flag("USE_SERVICE_ACCOUNTS", false, Bot, Sudo),
        setting("RCLONE_FLAGS", text(), None, User, Sudo),
        setting("ARIA2C_OPTIONS", Kind::Pairs, None, Bot, Owner),
        setting("QBIT_OPTIONS", Kind::Pairs, None, Bot, Owner),
        setting("USER_SESSION_CHATS", Kind::List(Box::new(text())), None, Bot, Owner),
        int_of("USER_SESSION_MAX_CLIENTS", 1, 8, Bot, Owner),
        int_of("USER_SESSION_IDLE", 0, 600, Bot, Owner),
        SettingSpec { secret: true, ..setting("USER_SESSION", text(), None, User, Owner) },
        flag("USE_HYPER", true, Bot, Sudo),
        int_of("HYPER_THREADS", 0, 0, Bot, Sudo),
        int_of("HYPER_PIPELINE", 0, 4, Bot, Sudo),
        int_of("HYPER_CHUNK", 0, 512 * 1024, Bot, Sudo),
        setting(
            "TRANSMISSION_MODE",
            choice(&["both", "bot", "user"]),
            Some(OptionValue::Str("both".into())),
            Bot,
            Sudo,
        ),
        setting("LEECH_LOG_CHAT", text(), None, Bot, Sudo),
    ]
}
