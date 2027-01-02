//! Settings for download, search and upload engines, including hosts, size limits and password dictionaries.

use super::{choice, int, setting, text};
use crate::schema::{Kind, PyShape, Scope, Sensitivity, SettingSpec};
use crate::task::options::OptionValue;

pub(super) fn settings() -> Vec<SettingSpec> {
    use Scope::{Bot, User};
    use Sensitivity::{Owner, Sudo};
    let flag = |key: &str, default, scope, who| setting(key, Kind::Bool, Some(OptionValue::Bool(default)), scope, who);
    let own = |key: &str| setting(key, text(), None, User, Sudo);
    let secret = |key: &str, scope| SettingSpec { secret: true, ..setting(key, text(), None, scope, Owner) };
    let words = |items: &[&str]| OptionValue::List(items.iter().map(|&i| OptionValue::Str(i.into())).collect());
    vec![
        own("MEGA_EMAIL"),
        secret("MEGA_PASSWORD", User),
        own("SEEDR_EMAIL"),
        secret("SEEDR_PASSWORD", User),
        flag("SEEDR_DELETE_FOLDER", false, User, Sudo),
        setting("UPHOSTER_SERVICE", text(), Some(OptionValue::Str("gofile".into())), User, Sudo),
        secret("GOFILE_TOKEN", User),
        own("GOFILE_FOLDER_ID"),
        flag("GOFILE_AUTO_CREATE_FOLDER", false, User, Sudo),
        secret("BUZZHEAVIER_TOKEN", User),
        own("BUZZHEAVIER_FOLDER_ID"),
        secret("PIXELDRAIN_KEY", User),
        secret("DEVUPLOADS_KEY", User),
        own("DEVUPLOADS_FOLDER"),
        secret("VIKINGFILE_HASH", User),
        own("VIKINGFILE_FOLDER"),
        secret("STREAMTAPE_LOGIN", User),
        secret("STREAMTAPE_KEY", User),
        setting("CLONE_CONTENT_TYPE", choice(&["all", "doc", "med"]), Some(OptionValue::Str("all".into())), User, Sudo),
        setting("CLONE_DUMP_CHATS", Kind::Python(PyShape::Dict), None, User, Sudo),
        own("CLONE_EXCLUDED_EXTENSIONS"),
        setting("CLONE_FILTERS", Kind::Python(PyShape::Dict), None, User, Sudo),
        setting("YT_DESP", text(), Some(OptionValue::Str("Uploaded with RMLX".into())), User, Sudo),
        setting("YT_TAGS", Kind::List(Box::new(text())), Some(words(&["telegram", "bot", "youtube"])), User, Sudo),
        setting("YT_CATEGORY_ID", int(1), Some(OptionValue::Int(22)), User, Sudo),
        setting(
            "YT_PRIVACY_STATUS",
            choice(&["public", "private", "unlisted"]),
            Some(OptionValue::Str("unlisted".into())),
            User,
            Sudo,
        ),
        setting("CLONE_TG_LIMIT", int(0), Some(OptionValue::Int(10000)), Bot, Sudo),
        setting("JD_EMAIL", text(), None, Bot, Sudo),
        secret("JD_PASS", Bot),
        SettingSpec { secret: true, ..setting("USENET_SERVERS", Kind::Python(PyShape::Servers), None, Bot, Owner) },
        setting("SABNZBD_OPTIONS", Kind::Pairs, None, Bot, Owner),
        setting("HYDRA_IP", text(), None, Bot, Owner),
        secret("HYDRA_API_KEY", Bot),
        setting("CPU_LIMIT", int(0), Some(OptionValue::Int(20)), Bot, Sudo),
        setting("RCLONE_SERVE_URL", text(), None, Bot, Owner),
        setting(
            "RCLONE_SERVE_PORT",
            Kind::Int { min: Some(1), max: Some(65535) },
            Some(OptionValue::Int(8081)),
            Bot,
            Owner,
        ),
        setting("RCLONE_SERVE_USER", text(), None, Bot, Owner),
        secret("RCLONE_SERVE_PASS", Bot),
        setting("RSS_CHAT", text(), None, Bot, Sudo),
        setting("RSS_DELAY", int(1), Some(OptionValue::Int(600)), Bot, Sudo),
        setting("RSS_SIZE_LIMIT", Kind::Float { min: Some(0.0), max: None }, Some(OptionValue::Float(0.0)), Bot, Sudo),
        setting("SEARCH_API_LINK", text(), None, Bot, Sudo),
        setting("SEARCH_LIMIT", int(0), Some(OptionValue::Int(0)), Bot, Sudo),
        setting("SEARCH_PLUGINS", Kind::List(Box::new(text())), None, Bot, Owner),
    ]
}
