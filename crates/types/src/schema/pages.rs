//! Layout of the `/usetting` pages and `/bsetting` groups in WZML-X's order. `Page`, `page`: keys, links and Back
//! target; also on/off, limit, restart and protected key lists. Undeclared keys are skipped.

use crate::StoredFile;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Page {
    pub id: &'static str,
    pub back: Option<&'static str>,
    pub links: &'static [&'static str],
    pub keys: &'static [&'static str],
}

const fn page(
    id: &'static str,
    back: Option<&'static str>,
    links: &'static [&'static str],
    keys: &'static [&'static str],
) -> Page {
    Page { id, back, links, keys }
}

const MAIN: Option<&str> = Some("main");

pub const USER_PAGES: &[Page] = &[
    page("main", None, &["general", "mirror", "leech", "uphoster", "ffset", "clone", "ytdlp", "ai"], &[]),
    page(
        "general",
        MAIN,
        &[],
        &[
            "DEFAULT_UPLOAD",
            "USER_TOKENS",
            "DEFAULT_LANG",
            "NAME_SWAP",
            "EXCLUDED_EXTENSIONS",
            "UPLOAD_PATHS",
            "BOT_PM",
            "SAVE_MODE",
        ],
    ),
    page(
        "leech",
        MAIN,
        &["thumb"],
        &[
            "LEECH_SPLIT_SIZE",
            "LEECH_DUMP_CHATS",
            "LEECH_PREFIX",
            "LEECH_SUFFIX",
            "LEECH_CAPTION",
            "LEECH_FONT",
            "SHOW_MEDIAINFO",
            "AS_DOCUMENT",
            "EQUAL_SPLITS",
            "MEDIA_GROUP",
        ],
    ),
    page("thumb", Some("leech"), &[], &["THUMBNAIL", "AUTO_THUMBNAIL", "THUMBNAIL_LAYOUT"]),
    page(
        "uphoster",
        MAIN,
        &["gofile", "buzzheavier", "pixeldrain", "devuploads", "vikingfile", "streamtape"],
        &["UPHOSTER_SERVICE"],
    ),
    page("gofile", Some("uphoster"), &[], &["GOFILE_TOKEN", "GOFILE_FOLDER_ID", "GOFILE_AUTO_CREATE_FOLDER"]),
    page("buzzheavier", Some("uphoster"), &[], &["BUZZHEAVIER_TOKEN", "BUZZHEAVIER_FOLDER_ID"]),
    page("pixeldrain", Some("uphoster"), &[], &["PIXELDRAIN_KEY"]),
    page("devuploads", Some("uphoster"), &[], &["DEVUPLOADS_KEY", "DEVUPLOADS_FOLDER"]),
    page("vikingfile", Some("uphoster"), &[], &["VIKINGFILE_HASH", "VIKINGFILE_FOLDER"]),
    page("streamtape", Some("uphoster"), &[], &["STREAMTAPE_LOGIN", "STREAMTAPE_KEY"]),
    page(
        "mirror",
        MAIN,
        &["rclone", "gdrive", "mega", "seedr"],
        &["DRIVE_CAT_MODE", "MIRROR_PREFIX", "MIRROR_SUFFIX", "MIRROR_NAME_SWAP"],
    ),
    page("rclone", Some("mirror"), &[], &["RCLONE_CONFIG", "RCLONE_PATH", "RCLONE_FLAGS"]),
    page("gdrive", Some("mirror"), &[], &["TOKEN_PICKLE", "GDRIVE_ID", "INDEX_URL", "STOP_DUPLICATE", "DRIVE_CAT"]),
    page("mega", Some("mirror"), &[], &["MEGA_EMAIL", "MEGA_PASSWORD"]),
    page("seedr", Some("mirror"), &[], &["SEEDR_EMAIL", "SEEDR_PASSWORD", "SEEDR_DELETE_FOLDER"]),
    page(
        "clone",
        MAIN,
        &[],
        &["USER_SESSION", "CLONE_DUMP_CHATS", "CLONE_CONTENT_TYPE", "CLONE_EXCLUDED_EXTENSIONS", "CLONE_FILTERS"],
    ),
    page("ffset", MAIN, &[], &["FFMPEG_CMDS", "METADATA", "AUDIO_METADATA", "VIDEO_METADATA", "SUBTITLE_METADATA"]),
    page(
        "ytdlp",
        MAIN,
        &[],
        &[
            "YT_DLP_OPTIONS",
            "USER_COOKIE_FILE",
            "USE_DEFAULT_COOKIE",
            "YT_DESP",
            "YT_TAGS",
            "YT_CATEGORY_ID",
            "YT_PRIVACY_STATUS",
        ],
    ),
    page("ai", MAIN, &[], &["AI_ENABLED", "AI_AUTO_RUN", "AI_CLEAN_NAMES", "AI_API_KEY"]),
];

pub const USER_FILES: &[(&str, StoredFile)] = &[
    ("THUMBNAIL", StoredFile::Thumbnail),
    ("RCLONE_CONFIG", StoredFile::RcloneConf),
    ("TOKEN_PICKLE", StoredFile::TokenPickle),
    ("USER_COOKIE_FILE", StoredFile::Cookies),
];

pub const ON_OFF: &[&str] = &[
    "DISABLE_TORRENTS",
    "DISABLE_LEECH",
    "DISABLE_MIRROR",
    "DISABLE_BULK",
    "DISABLE_MULTI",
    "DISABLE_SEED",
    "DISABLE_FF_MODE",
    "DISABLE_SCREENSHOTS",
    "DISABLE_MEGA",
    "DISABLE_PLUGINS",
    "DISABLE_JD",
    "DISABLE_NZB",
    "DISABLE_SEEDR",
    "DISABLE_RSS",
    "DISABLE_SEARCH",
    "DISABLE_STREAM",
    "DISABLE_YTDLP",
    "DISABLE_QBIT",
    "DISABLE_ARIA2",
    "DISABLE_RCLONE",
    "DISABLE_GDRIVE",
];

pub const LIMITS: &[(&str, &str)] = &[
    ("DIRECT_LIMIT", " GB"),
    ("MEGA_LIMIT", " GB"),
    ("TORRENT_LIMIT", " GB"),
    ("GD_DL_LIMIT", " GB"),
    ("RC_DL_LIMIT", " GB"),
    ("CLONE_LIMIT", " GB"),
    ("JD_LIMIT", " GB"),
    ("NZB_LIMIT", " GB"),
    ("SEEDR_LIMIT", " GB"),
    ("YTDLP_LIMIT", " GB"),
    ("PLAYLIST_LIMIT", ""),
    ("LEECH_LIMIT", " GB"),
    ("EXTRACT_LIMIT", " GB"),
    ("ARCHIVE_LIMIT", " GB"),
    ("STORAGE_LIMIT", " GB"),
    ("DAILY_TASK_LIMIT", ""),
    ("DAILY_MIRROR_LIMIT", " GB"),
    ("DAILY_LEECH_LIMIT", " GB"),
    ("CPU_LIMIT", "%"),
    ("RSS_SIZE_LIMIT", " GB"),
    ("SEARCH_LIMIT", ""),
    ("STATUS_LIMIT", ""),
];

pub const RESTART: &[&str] = &[
    "STREAM_TOKENS",
    "CMD_SUFFIX",
    "OWNER_ID",
    "USER_SESSION_STRING",
    "TELEGRAM_HASH",
    "TELEGRAM_API",
    "BOT_TOKEN",
    "TG_PROXY",
    "HELPER_TOKENS",
    "HELPER_STRINGS",
    "HELPER_BOT_PROXIES",
    "HELPER_USER_PROXIES",
    "STREAM_GATE",
    "DAEMON_IDLE_STOP",
    "DISABLE_PLUGINS",
    "PLUGIN_INDEXES",
    "PLUGIN_GITHUB_TOKEN",
    "DATABASE_URL",
    "PORT",
];

pub const NO_RESET: &[&str] = &["TELEGRAM_HASH", "TELEGRAM_API", "OWNER_ID", "BOT_TOKEN", "DATABASE_URL"];
