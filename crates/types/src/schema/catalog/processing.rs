//! Processing settings: excluded extensions, rename rules, thumbnail grids, ffmpeg presets and cores, and whether
//! users may write raw ffmpeg commands.

use super::{int, setting, text};
use crate::schema::{Kind, PyShape, Scope, Sensitivity, SettingSpec};
use crate::task::leech::BOT_PART_LIMIT;
use crate::task::options::OptionValue;

pub(super) fn settings() -> Vec<SettingSpec> {
    use Scope::{Bot, User};
    use Sensitivity::{Owner, Sudo};
    let flag = |key: &str, default, scope, who| setting(key, Kind::Bool, Some(OptionValue::Bool(default)), scope, who);
    let own = |key: &str| setting(key, text(), None, User, Sudo);
    let split = i64::try_from(BOT_PART_LIMIT).unwrap_or(i64::MAX);
    vec![
        own("EXCLUDED_EXTENSIONS"),
        own("NAME_SWAP"),
        flag("EQUAL_SPLITS", false, User, Sudo),
        setting("LEECH_SPLIT_SIZE", int(0), Some(OptionValue::Int(split)), User, Sudo),
        flag("AS_DOCUMENT", false, User, Sudo),
        own("THUMBNAIL_LAYOUT"),
        flag("AUTO_THUMBNAIL", false, User, Sudo),
        setting("FFMPEG_CMDS", Kind::Python(PyShape::DictOfLists), None, User, Sudo),
        own("METADATA"),
        own("AUDIO_METADATA"),
        own("VIDEO_METADATA"),
        own("SUBTITLE_METADATA"),
        SettingSpec { secret: true, ..setting("TMDB_ACCESS_TOKEN", text(), None, Bot, Owner) },
        setting("FFMPEG_CORES", text(), Some(OptionValue::Str("auto".into())), Bot, Owner),
        flag("ALLOW_USER_FFMPEG", false, Bot, Owner),
    ]
}
