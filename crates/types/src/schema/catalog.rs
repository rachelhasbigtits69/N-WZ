//! The core's operations and settings. `operations`: every operation with role and effect; `settings`: WZML-X keys and
//! defaults; helpers `op`, `field`, `setting` build entries.

use crate::schema::{Effect, Field, Kind, OpSpec, Role, Schema, Scope, Sensitivity, SettingSpec};
use crate::task::options::OptionValue;

mod ai;
mod downloads;
mod engines;
mod features;
mod hardening;
mod plugins;
mod processing;
mod release;
mod uploads;
mod web;

fn field(name: &str, kind: Kind, required: bool) -> Field {
    Field { name: name.into(), kind, required, description: format!("op.field.{name}") }
}

fn op(name: &str, role: Role, effect: Effect, fields: Vec<Field>) -> OpSpec {
    OpSpec { name: name.into(), description: format!("op.{name}"), input: Schema { fields }, role, effect }
}

pub(super) const fn int(min: i64) -> Kind {
    Kind::Int { min: Some(min), max: None }
}

pub(super) fn text() -> Kind {
    Kind::Str { choices: vec![] }
}

pub(super) fn choice(options: &[&str]) -> Kind {
    Kind::Str { choices: options.iter().map(|&o| o.into()).collect() }
}

pub fn operations() -> Vec<OpSpec> {
    use Effect::{Destructive, Read, Write};
    use Role::{Owner, Sudo, User};
    let task = || field("task", int(1), true);
    let user = || field("user", int(1), true);
    let chat = || vec![field("chat", Kind::Int { min: None, max: None }, true), field("thread", int(1), false)];
    let key = || field("key", text(), true);
    let value = || field("value", Kind::Any, false);
    let minutes = Kind::Int { min: Some(1), max: Some(5_256_000) };
    vec![
        op("submit", User, Write, vec![field("link", text(), true), field("args", text(), false)]),
        op("list_tasks", User, Read, vec![field("all", Kind::Bool, false)]),
        op("cancel", User, Destructive, vec![task()]),
        op("cancel_all", Sudo, Destructive, vec![]),
        op("force_start", Sudo, Write, vec![task(), field("only", choice(&["download", "upload"]), false)]),
        op("answer", User, Write, vec![field("prompt", int(1), true), field("answer", Kind::Any, true)]),
        op("get_user_setting", User, Read, vec![key()]),
        op("set_user_setting", User, Destructive, vec![key(), value()]),
        op("get_bot_setting", Sudo, Read, vec![key()]),
        op("set_bot_setting", Sudo, Destructive, vec![key(), value()]),
        op("authorize_user", Sudo, Write, vec![user()]),
        op("unauthorize_user", Sudo, Destructive, vec![user()]),
        op("authorize_chat", Sudo, Write, chat()),
        op("unauthorize_chat", Sudo, Destructive, chat()),
        op("blacklist", Sudo, Destructive, vec![user(), field("minutes", minutes, false)]),
        op("unblacklist", Sudo, Write, vec![user()]),
        op("add_sudo", Owner, Destructive, vec![user()]),
        op("remove_sudo", Owner, Destructive, vec![user()]),
        op("help", User, Read, vec![]),
        op("ping", User, Read, vec![]),
        op("stats", User, Read, vec![]),
        op("stats_system", Sudo, Read, vec![]),
        op("memory", Sudo, Read, vec![]),
        op("log", Sudo, Read, vec![]),
        op("restart", Sudo, Destructive, vec![]),
        op("restart_sessions", Sudo, Destructive, vec![]),
        op("update", Owner, Destructive, vec![]),
        op("shell", Owner, Destructive, vec![field("command", text(), true)]),
        op("audit", Owner, Read, vec![]),
        op("export_session", User, Write, vec![]),
        op("list_users", Sudo, Read, vec![]),
        op("broadcast", Sudo, Write, vec![]),
        op("plugins", Sudo, Write, vec![]),
        op("plugin_admin", Owner, Destructive, vec![field("plugin", text(), true)]),
        op("web_login", User, Write, vec![]),
        op("stream", User, Write, vec![]),
        op("sessions", User, Read, vec![]),
        op("end_session", User, Destructive, vec![field("session", text(), true)]),
        op("tokens", User, Read, vec![]),
        op(
            "create_token",
            User,
            Write,
            vec![
                field("scope", choice(&["read", "tasks", "settings", "admin"]), true),
                field("name", text(), true),
                field("days", int(1), false),
            ],
        ),
        op("revoke_token", User, Destructive, vec![field("token", text(), true)]),
        op("stream_delete", Sudo, Destructive, vec![field("token", text(), true)]),
        op("rename_files", User, Write, vec![field("prompt", int(1), true), field("renames", Kind::Any, true)]),
        op("daemon_ui", Owner, Write, vec![]),
        op("clone", User, Write, vec![field("link", text(), true), field("args", text(), false)]),
        op("remote_read", User, Read, vec![field("target", text(), true)]),
        op("remote_delete", User, Destructive, vec![field("target", text(), true)]),
        op("remote_clean", User, Destructive, vec![field("target", text(), true)]),
        op("rss", User, Write, vec![]),
        op("rss_all", Sudo, Write, vec![]),
        op("search", User, Read, vec![field("query", text(), false)]),
        op("seedr_link", User, Write, vec![field("link", text(), true)]),
    ]
}

pub(super) fn setting(
    key: &str,
    kind: Kind,
    default: Option<OptionValue>,
    scope: Scope,
    sensitivity: Sensitivity,
) -> SettingSpec {
    SettingSpec {
        key: key.into(),
        kind,
        default,
        scope,
        sensitivity,
        secret: false,
        description: format!("setting.{}", key.to_lowercase()),
    }
}

pub fn settings() -> Vec<SettingSpec> {
    use Sensitivity::{Locked, Owner, Sudo};
    let set = |key: &str, kind, default, sensitivity, secret| SettingSpec {
        secret,
        ..setting(key, kind, default, Scope::Bot, sensitivity)
    };
    let count = |key: &str, default| set(key, int(0), Some(OptionValue::Int(default)), Sudo, false);
    let engine =
        |key: &str| set(key, choice(&["builtin", "aria2"]), Some(OptionValue::Str("builtin".into())), Sudo, false);
    let gigabytes = Kind::Float { min: Some(0.0), max: None };

    let mut all = vec![
        set("OWNER_ID", int(1), None, Locked, false),
        set("BOT_TOKEN", text(), None, Locked, true),
        set("DATABASE_URL", text(), None, Locked, true),
        set("MASTER_KEY", text(), None, Locked, true),
        set("ALLOW_PRIVATE_URLS", Kind::Bool, Some(OptionValue::Bool(false)), Locked, false),
        set("SUDO_USERS", Kind::List(Box::new(int(1))), None, Owner, false),
        set("BLACKLIST_USERS", Kind::List(Box::new(int(1))), None, Owner, false),
        set("AUTHORIZED_CHATS", Kind::List(Box::new(text())), None, Owner, false),
        count("QUEUE_ALL", 0),
        count("QUEUE_DOWNLOAD", 0),
        count("QUEUE_UPLOAD", 0),
        SettingSpec { scope: Scope::User, ..count("BOT_MAX_TASKS", 0) },
        SettingSpec { scope: Scope::User, ..count("USER_MAX_TASKS", 0) },
        count("USER_TIME_INTERVAL", 0),
        count("DAILY_TASK_LIMIT", 0),
        count("AUTO_DELETE_MESSAGE_DURATION", 0),
        count("DAEMON_IDLE_STOP", 10),
        count("STATUS_LIMIT", 10),
        count("PLAYLIST_LIMIT", 0),
        set("STATUS_UPDATE_INTERVAL", int(5), Some(OptionValue::Int(15)), Sudo, false),
        engine("DEFAULT_TORRENT_ENGINE"),
        engine("DEFAULT_DIRECT_ENGINE"),
        set(
            "LOG_LEVEL",
            choice(&["error", "warn", "info", "debug", "trace"]),
            Some(OptionValue::Str("info".into())),
            Sudo,
            false,
        ),
        SettingSpec {
            scope: Scope::User,
            ..set("DEFAULT_LANG", choice(&["en", "bn"]), Some(OptionValue::Str("en".into())), Sudo, false)
        },
        set("ENABLE_SHELL", Kind::Bool, Some(OptionValue::Bool(false)), Locked, false),
        set("TELEGRAM_API", int(0), None, Owner, false),
        set("TELEGRAM_HASH", text(), None, Owner, true),
        set("USER_SESSION_STRING", text(), None, Owner, true),
        set("HELPER_TOKENS", Kind::List(Box::new(text())), None, Owner, true),
        set("HELPER_STRINGS", Kind::List(Box::new(text())), None, Owner, true),
        set("HELPER_BOT_PROXIES", text(), None, Owner, true),
        set("HELPER_USER_PROXIES", text(), None, Owner, true),
        set("STREAM_TOKENS", Kind::List(Box::new(text())), None, Owner, true),
        set("TG_PROXY", text(), None, Owner, true),
        set("CMD_SUFFIX", text(), None, Sudo, false),
        set("FORCE_SUB_IDS", Kind::List(Box::new(text())), None, Sudo, false),
        SettingSpec { scope: Scope::User, ..set("BOT_PM", Kind::Bool, Some(OptionValue::Bool(false)), Sudo, false) },
        count("VERIFY_TIMEOUT", 0),
        set("PROTECTED_API", text(), None, Owner, true),
        set("LOGIN_PASS", text(), None, Owner, true),
        set("EXPORT_SESSION", Kind::Bool, Some(OptionValue::Bool(true)), Sudo, false),
    ];
    all.extend(
        [
            "DIRECT",
            "MEGA",
            "TORRENT",
            "GD_DL",
            "RC_DL",
            "CLONE",
            "JD",
            "NZB",
            "SEEDR",
            "YTDLP",
            "LEECH",
            "EXTRACT",
            "ARCHIVE",
            "STORAGE",
            "DAILY_MIRROR",
            "DAILY_LEECH",
        ]
        .map(|name| set(&format!("{name}_LIMIT"), gigabytes.clone(), Some(OptionValue::Float(0.0)), Sudo, false)),
    );
    all.extend(downloads::settings());
    all.extend(processing::settings());
    all.extend(uploads::settings());
    all.extend(hardening::settings());
    all.extend(plugins::settings());
    all.extend(features::settings());
    all.extend(web::settings());
    all.extend(engines::settings());
    all.extend(ai::settings());
    all.extend(release::settings());
    all
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, HashSet};

    use super::{operations, settings};
    use crate::schema::{Kind, SchemaError, Sensitivity, SettingSpec};
    use crate::task::options::OptionValue;

    #[test]
    fn names_are_unique() {
        let ops = operations();
        let keys = settings();
        assert_eq!(ops.iter().map(|o| &o.name).collect::<HashSet<_>>().len(), ops.len());
        assert_eq!(keys.iter().map(|s| &s.key).collect::<HashSet<_>>().len(), keys.len());
    }

    #[test]
    fn every_default_fits_its_kind() {
        for setting in settings() {
            if let Some(default) = &setting.default {
                assert_eq!(setting.validate(default), Ok(()), "{}", setting.key);
            }
        }
    }

    #[test]
    fn a_blacklist_lasts_ten_years_at_most() {
        let blacklist = operations().into_iter().find(|o| o.name == "blacklist").unwrap();
        let input = |minutes| {
            BTreeMap::from([("user".into(), OptionValue::Int(5)), ("minutes".into(), OptionValue::Int(minutes))])
        };
        assert_eq!(blacklist.input.validate(&input(5_256_000)), Ok(()));
        assert!(blacklist.input.validate(&input(5_256_001)).is_err());
    }

    #[test]
    fn every_token_hash_session_and_password_is_a_secret() {
        let settings = settings();
        let declared = [
            "USER_SESSION",
            "TELEGRAM_HASH",
            "USER_SESSION_STRING",
            "HELPER_TOKENS",
            "HELPER_STRINGS",
            "HELPER_BOT_PROXIES",
            "HELPER_USER_PROXIES",
            "STREAM_TOKENS",
            "TG_PROXY",
            "PROTECTED_API",
            "LOGIN_PASS",
            "WEB_ACCESS_PASSWORD",
        ];
        for key in declared {
            assert!(settings.iter().any(|s| s.key == key), "{key} isn't declared");
        }
        let words = ["TOKEN", "HASH", "SESSION", "STRING", "PASS", "PROX", "KEY", "API"];
        let named =
            |s: &&SettingSpec| !matches!(s.key.as_str(), "USER_SESSION_CHATS" | "TRUSTED_PROXIES" | "SEARCH_API_LINK");
        for s in settings.iter().filter(|s| !matches!(s.kind, Kind::Bool | Kind::Int { .. })).filter(named) {
            if words.iter().any(|w| s.key.contains(w)) {
                assert!(s.secret && s.sensitivity != Sensitivity::Sudo, "{}", s.key);
            }
        }
    }

    #[test]
    fn a_tool_option_without_an_equals_sign_is_refused() {
        let aria2 = settings().into_iter().find(|s| s.key == "ARIA2C_OPTIONS").unwrap();
        let options = |items: &[&str]| OptionValue::List(items.iter().map(|&i| OptionValue::Str(i.into())).collect());
        assert_eq!(aria2.validate(&options(&["split=16", "seed-ratio=1.0"])), Ok(()));
        assert!(aria2.validate(&options(&["split=16", "max-tries"])).is_err());
        assert!(aria2.validate(&options(&["=16"])).is_err());
    }

    #[test]
    fn a_python_dict_setting_must_hold_its_shape() {
        let find = |key: &str| settings().into_iter().find(|s| s.key == key).unwrap();
        let text = |t: &str| OptionValue::Str(t.into());
        let ffmpeg = find("FFMPEG_CMDS");
        assert_eq!(ffmpeg.validate(&text("{'sub': ['-i mltb.mkv -c copy mltb.out.mkv']}")), Ok(()));
        assert_eq!(ffmpeg.validate(&text("{'sub': '-i mltb.mkv'}")), Err(SchemaError::WrongType("FFMPEG_CMDS".into())));
        assert!(ffmpeg.validate(&text("__import__('os')")).is_err());
        assert_eq!(find("UPLOAD_PATHS").validate(&text("{'films': 'gd:Films'}")), Ok(()));
        assert!(find("LEECH_FONT").validate(&text("script")).is_err());
    }

    #[test]
    fn a_usenet_server_without_a_host_is_refused() {
        let servers = settings().into_iter().find(|s| s.key == "USENET_SERVERS").unwrap();
        let text = |t: &str| OptionValue::Str(t.into());
        assert_eq!(servers.validate(&text("[{'name': 'main', 'host': 'news.example.com', 'port': 563}]")), Ok(()));
        for bad in ["[{'name': 'main', 'port': 563}]", "[{'name': 'main', 'host': ''}]", "{'host': 'x'}"] {
            assert_eq!(servers.validate(&text(bad)), Err(SchemaError::WrongType("USENET_SERVERS".into())), "{bad}");
        }
    }

    #[test]
    fn host_level_keys_are_locked() {
        let settings = settings();
        for key in [
            "OWNER_ID",
            "BOT_TOKEN",
            "DATABASE_URL",
            "MASTER_KEY",
            "ALLOW_PRIVATE_URLS",
            "ENABLE_SHELL",
            "AI_BASE_URL",
            "UPDATE_URL",
        ] {
            let setting = settings.iter().find(|s| s.key == key).expect(key);
            assert_eq!(setting.sensitivity, Sensitivity::Locked, "{key}");
        }
    }
}
