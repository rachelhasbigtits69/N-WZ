//! Feature settings: disable switches, images, time zone, session key lifetime and owner-only reports.

use super::{choice, int, setting, text};
use crate::schema::{Kind, PyShape, Scope, Sensitivity, SettingSpec};
use crate::task::options::OptionValue;

const SWITCHES: [(&str, bool); 20] = [
    ("DISABLE_TORRENTS", false),
    ("DISABLE_LEECH", false),
    ("DISABLE_MIRROR", false),
    ("DISABLE_BULK", false),
    ("DISABLE_MULTI", false),
    ("DISABLE_SEED", false),
    ("DISABLE_FF_MODE", false),
    ("DISABLE_SCREENSHOTS", false),
    ("DISABLE_MEGA", false),
    ("DISABLE_JD", true),
    ("DISABLE_NZB", true),
    ("DISABLE_SEEDR", true),
    ("DISABLE_RSS", false),
    ("DISABLE_SEARCH", false),
    ("DISABLE_STREAM", false),
    ("DISABLE_YTDLP", false),
    ("DISABLE_QBIT", false),
    ("DISABLE_ARIA2", false),
    ("DISABLE_RCLONE", false),
    ("DISABLE_GDRIVE", false),
];

pub(super) fn settings() -> Vec<SettingSpec> {
    use Scope::{Bot, User};
    use Sensitivity::{Owner, Sudo};
    let flag = |key: &str, default, who| setting(key, Kind::Bool, Some(OptionValue::Bool(default)), Bot, who);
    let word = |key: &str, options: &[&str], default: &str, scope| {
        setting(key, choice(options), Some(OptionValue::Str(default.into())), scope, Sudo)
    };
    let sources = Kind::List(Box::new(choice(&["wallpaperflare", "wallhaven", "peapix"])));
    let mut all: Vec<_> = SWITCHES.iter().map(|&(key, default)| flag(key, default, Sudo)).collect();
    all.extend([
        setting("IMAGES", Kind::List(Box::new(text())), None, Bot, Sudo),
        flag("USE_IMAGES", false, Sudo),
        setting("IMG_SEARCH", text(), None, Bot, Sudo),
        setting("IMG_PAGE", int(1), Some(OptionValue::Int(1)), Bot, Sudo),
        setting(
            "IMG_SOURCES",
            sources,
            Some(OptionValue::List(vec![OptionValue::Str("wallpaperflare".into())])),
            Bot,
            Sudo,
        ),
        word("DEFAULT_UPLOAD", &["gd", "rc"], "rc", User),
        flag("MEDIA_STORE", true, Sudo),
        flag("DELETE_LINKS", false, Sudo),
        flag("SAFE_MODE", false, Sudo),
        flag("SOURCE_LINK", false, Sudo),
        flag("SAVE_MSG", false, Sudo),
        flag("SHOW_EXTRA_CMDS", false, Sudo),
        flag("CLEAN_LOG_MSG", false, Sudo),
        setting("EXCEP_CHATS", Kind::List(Box::new(int(i64::MIN))), None, Bot, Sudo),
        setting("EXTRA_BUTTONS", Kind::Python(PyShape::Dict), None, Bot, Sudo),
        flag("INC_TASK_NOTIFY", false, Sudo),
        flag("INC_TASK_RESUME", false, Sudo),
        flag("SET_COMMANDS", true, Sudo),
        setting("TIMEZONE", text(), Some(OptionValue::Str("Asia/Kolkata".into())), Bot, Sudo),
        setting("LINKS_LOG_ID", Kind::Int { min: None, max: None }, None, Bot, Sudo),
        word("THROTTLE_SERVICES", &["auto", "always", "never"], "auto", Bot),
        setting("USER_SESSION_KEY_TTL", int(1), Some(OptionValue::Int(43200)), Bot, Owner),
        flag("ENABLE_TELEMETRY", false, Owner),
    ]);
    all
}
