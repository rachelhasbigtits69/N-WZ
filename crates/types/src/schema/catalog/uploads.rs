//! Upload settings: captions, named chats and destinations, and Drive categories.

use super::{choice, setting, text};
use crate::schema::{Kind, PyShape, Scope, Sensitivity, SettingSpec};
use crate::task::options::OptionValue;

pub(super) fn settings() -> Vec<SettingSpec> {
    use Scope::{Bot, User};
    use Sensitivity::{Owner, Sudo};
    let flag = |key: &str, default, scope, who| setting(key, Kind::Bool, Some(OptionValue::Bool(default)), scope, who);
    let own = |key: &str| setting(key, text(), None, User, Sudo);
    vec![
        flag("MEDIA_GROUP", false, User, Sudo),
        own("LEECH_PREFIX"),
        own("LEECH_SUFFIX"),
        own("LEECH_CAPTION"),
        setting("LEECH_FONT", choice(&["b", "i", "u", "s", "code", "pre", "blockquote", "spoiler"]), None, User, Sudo),
        setting("LEECH_DUMP_CHATS", Kind::Python(PyShape::Dict), None, User, Sudo),
        flag("SHOW_MEDIAINFO", false, User, Sudo),
        flag("SAVE_MODE", false, User, Sudo),
        own("MIRROR_PREFIX"),
        own("MIRROR_SUFFIX"),
        own("MIRROR_NAME_SWAP"),
        own("GDRIVE_ID"),
        own("INDEX_URL"),
        flag("STOP_DUPLICATE", false, User, Sudo),
        flag("IS_TEAM_DRIVE", false, Bot, Sudo),
        setting("GD_DESP", text(), Some(OptionValue::Str("Uploaded with RMLX".into())), Bot, Sudo),
        flag("DRIVE_CATEGORY_MODE", false, Bot, Sudo),
        setting("DRIVE_CATEGORY_SA", text(), None, Bot, Owner),
        setting("DRIVE_CAT", text(), None, User, Sudo),
        flag("DRIVE_CAT_MODE", false, User, Sudo),
        own("RCLONE_PATH"),
        setting("UPLOAD_PATHS", Kind::Python(PyShape::Dict), None, User, Sudo),
        flag("USER_TOKENS", false, User, Sudo),
        flag("SHOW_CLOUD_LINK", true, Bot, Sudo),
        setting("MIRROR_LOG_ID", text(), None, Bot, Sudo),
        setting("AUTHOR_NAME", text(), Some(OptionValue::Str("RMLX".into())), Bot, Sudo),
        setting("AUTHOR_URL", text(), Some(OptionValue::Str("https://t.me/WZMLX_Updates".into())), Bot, Sudo),
    ]
}
