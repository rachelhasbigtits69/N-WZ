//! Bot and user settings through the door, secrets masked on reads. `setting`: unmasked, server use only, never sent to
//! callers; `seen`: what a user may know of a value, for the bot's accounts, paths and dicts but its FFmpeg presets
//! only that it is set; `default_upload`: a user's cloud for a task naming none; `set_bot_setting`: also needs the
//! setting's editor role, locked ones never; `user_setting`, `set_user_setting`: user-scoped keys; `ai_user`: unmasked
//! AI key for the provider only; `store_session`: the vault's only write of `USER_SESSION`. AI keys require
//! `MASTER_KEY`.

use std::path::PathBuf;

use rmlx_store::StoreError;
use rmlx_tools::cpu;
use rmlx_types::{
    Actor, ChatRef, Destination, Kind, OptionValue, Role, SchemaError, Scope, Secret, SettingSpec, Settings as _,
    TaskSpec, UserId, settings,
};
use tracing::warn;

use super::{Core, CoreError};
use crate::access::allowlist;
use crate::access::auth::AuthError;
use crate::access::gates::Refusal;
use crate::access::gates::switches;
use crate::clock;
use crate::config::categories::{self, Category};
use crate::config::settings::{ConfigError, UserSettings};

mod daemons;
pub mod files;

const SESSION: &str = "USER_SESSION";

const SEALED_ONLY: [&str; 1] = ["AI_API_KEY"];

const PRIVATE: [&str; 11] = [
    "MEGA_EMAIL",
    "SEEDR_EMAIL",
    "GDRIVE_ID",
    "INDEX_URL",
    "DRIVE_CAT",
    "RCLONE_PATH",
    "RCLONE_FLAGS",
    "GOFILE_FOLDER_ID",
    "BUZZHEAVIER_FOLDER_ID",
    "DEVUPLOADS_FOLDER",
    "VIKINGFILE_FOLDER",
];

#[derive(Debug, Clone, PartialEq)]
pub struct UserValue {
    pub key: String,
    pub value: Option<OptionValue>,
    pub own: bool,
    pub hidden: bool,
}

#[derive(Debug, Clone, Default)]
pub struct AiUser {
    pub enabled: bool,
    pub auto_run: bool,
    pub clean_names: bool,
    pub lang: String,
    pub key: Option<Secret>,
}

impl Core {
    #[must_use]
    pub fn setting(&self, key: &str) -> Option<OptionValue> {
        rmlx_types::Settings::get(&*self.config, key)
    }

    pub async fn default_upload(&self, user: UserId) -> Result<Destination, CoreError> {
        let own = self.config.user(user).await?;
        let drive = own.get("DEFAULT_UPLOAD") == Some(OptionValue::Str("gd".into()));
        Ok(switches::default_upload(drive, &*self.config))
    }

    pub async fn ai_user(&self, user: UserId) -> Result<AiUser, CoreError> {
        let own = self.config.user(user).await?;
        let on = |key| matches!(own.get(key), Some(OptionValue::Bool(true)));
        let key = match own.own_value("AI_API_KEY") {
            Some(OptionValue::Str(key)) if !key.is_empty() => Some(Secret::new(key)),
            _ => None,
        };
        let lang = match own.get("DEFAULT_LANG") {
            Some(OptionValue::Str(lang)) => lang,
            _ => "en".into(),
        };
        Ok(AiUser {
            enabled: on("AI_ENABLED"),
            auto_run: on("AI_AUTO_RUN"),
            clean_names: on("AI_CLEAN_NAMES"),
            lang,
            key,
        })
    }

    pub async fn categories(&self, user: UserId) -> Result<Vec<Category>, CoreError> {
        let own = self.config.user(user).await?;
        Ok(categories::all(&*self.config, &own, self.categories_file().await.as_deref()))
    }

    pub async fn ffmpeg_presets(&self, user: UserId) -> Result<Vec<String>, CoreError> {
        let own = self.config.user(user).await?;
        Ok(allowlist::ffmpeg::presets(&own).into_iter().map(|(name, _)| name).collect())
    }

    pub(super) async fn shared_drives(&self, spec: &TaskSpec, role: Role) -> Vec<String> {
        match &spec.dest {
            Destination::GDrive { id: Some(_), .. } if role < Role::Sudo => {
                let text = self.categories_file().await;
                categories::file(text.as_deref().unwrap_or_default()).into_iter().map(|c| c.drive_id).collect()
            }
            _ => Vec::new(),
        }
    }

    pub(super) async fn categories_file(&self) -> Option<String> {
        let read =
            async { Some(tokio::fs::read_to_string(self.tasks.store.file(categories::FILE).await.ok()??).await) };
        read.await?.inspect_err(|error| warn!(%error, "categories.txt can't be read")).ok()
    }

    pub async fn bot_settings(
        &self,
        actor: &Actor,
        chat: Option<ChatRef>,
    ) -> Result<Vec<(String, OptionValue)>, CoreError> {
        self.check(actor, &self.ops.get_bot_setting, None, chat).await?;
        Ok(self.config.list(&*self.config))
    }

    pub async fn bot_setting(
        &self,
        actor: &Actor,
        chat: Option<ChatRef>,
        key: &str,
    ) -> Result<Option<OptionValue>, CoreError> {
        self.check(actor, &self.ops.get_bot_setting, None, chat).await?;
        Ok(self.config.shown(&*self.config, key))
    }

    pub async fn set_bot_setting(
        &self,
        actor: &Actor,
        chat: Option<ChatRef>,
        key: &str,
        value: Option<OptionValue>,
    ) -> Result<(), CoreError> {
        let role = self.check(actor, &self.ops.set_bot_setting, None, chat).await?;
        let spec = setting(key)?;
        let Some(editor) = spec.editor() else { return Err(ConfigError::Locked(key.into()).into()) };
        if role < editor {
            return self
                .refused(actor, &self.ops.set_bot_setting.name, None, Err(AuthError::Needs(editor).into()))
                .await;
        }
        if let Some(value) = &value {
            spec.validate(value).map_err(ConfigError::from)?;
            if key == "TIMEZONE" && !matches!(value, OptionValue::Str(zone) if clock::known_zone(zone)) {
                return Err(ConfigError::Invalid(SchemaError::NotAChoice(key.into())).into());
            }
            if key == "FFMPEG_CORES" && !matches!(value, OptionValue::Str(spec) if cpu::known(spec, &cpu::allowed())) {
                return Err(ConfigError::Invalid(SchemaError::NotAChoice(key.into())).into());
            }
            allowlist::pattern(key, value).map_err(CoreError::Refused)?;
            allowlist::sane(key, value).map_err(CoreError::Refused)?;
        }
        self.sealed_only(key, value.as_ref())?;
        let rss = self.rss_wanted();
        self.config.set(key, value).await?;
        self.follow_rss(rss);
        self.audit.record(actor, &self.ops.set_bot_setting.name, key, "ok").await;
        if key == "WEB_ACCESS_PASSWORD"
            && let Some(OptionValue::Int(owner)) = self.config.get("OWNER_ID")
        {
            self.end_web_access(self.auth.identify(owner).await?).await?;
        }
        if let Some(daemon) = daemons::daemon_of(key) {
            self.apply_options(daemon, self.config.get(key)).await;
        }
        if key.starts_with("QUEUE_") {
            self.tasks.promote();
        }
        Ok(())
    }

    pub async fn user_setting(
        &self,
        actor: &Actor,
        chat: Option<ChatRef>,
        key: &str,
    ) -> Result<Option<OptionValue>, CoreError> {
        self.check(actor, &self.ops.get_user_setting, None, chat).await?;
        let spec = user_setting(key)?;
        Ok(self.seen(&self.config.user(actor.user).await?, spec).value)
    }

    fn seen(&self, user: &UserSettings, spec: SettingSpec) -> UserValue {
        let own = user.own(&spec.key);
        let value = self.config.shown(user, &spec.key);
        let dict = matches!(spec.kind, Kind::Python(_)) && spec.key != "FFMPEG_CMDS";
        let private = spec.secret || dict || PRIVATE.contains(&&*spec.key);
        let hidden = !own && private && value.as_ref().is_some_and(|v| *v != OptionValue::Str(String::new()));
        let value = if hidden { Some(OptionValue::Str("***".into())) } else { value };
        UserValue { key: spec.key, value, own, hidden }
    }

    pub async fn user_settings(&self, actor: &Actor, chat: Option<ChatRef>) -> Result<Vec<UserValue>, CoreError> {
        self.check(actor, &self.ops.get_user_setting, None, chat).await?;
        let user = self.config.user(actor.user).await?;
        let mut keys: Vec<_> = settings().into_iter().filter(personal).collect();
        keys.sort_by(|a, b| a.key.cmp(&b.key));
        Ok(keys.into_iter().map(|spec| self.seen(&user, spec)).collect())
    }

    pub async fn set_user_setting(
        &self,
        actor: &Actor,
        chat: Option<ChatRef>,
        key: &str,
        value: Option<OptionValue>,
    ) -> Result<(), CoreError> {
        let role = self.check(actor, &self.ops.set_user_setting, None, chat).await?;
        if key == SESSION {
            return Err(CoreError::Refused(Refusal::new("core.session_vault", &[])));
        }
        let spec = user_setting(key)?;
        if let Some(value) = &value {
            spec.validate(value).map_err(ConfigError::from)?;
            allowlist::setting(key, value, role).map_err(CoreError::Refused)?;
            allowlist::pattern(key, value).map_err(CoreError::Refused)?;
            allowlist::sane(key, value).map_err(CoreError::Refused)?;
        }
        self.sealed_only(key, value.as_ref())?;
        let records = self.records.lock().await;
        self.edit_user(&records, actor.user, |user| {
            match value {
                Some(value) => user.settings.insert(key.into(), value),
                None => user.settings.remove(key),
            };
            Ok(())
        })
        .await
    }

    fn sealed_only(&self, key: &str, value: Option<&OptionValue>) -> Result<(), CoreError> {
        let master = matches!(self.setting("MASTER_KEY"), Some(OptionValue::Str(k)) if !k.trim().is_empty());
        if value.is_some() && SEALED_ONLY.contains(&key) && !master {
            return Err(CoreError::Refused(Refusal::new("ai.key_needs_master", &[])));
        }
        Ok(())
    }

    pub(crate) async fn store_session(&self, user: UserId, sealed: Option<String>) -> Result<(), CoreError> {
        let records = self.records.lock().await;
        self.edit_user(&records, user, |record| {
            match sealed {
                Some(sealed) => record.settings.insert(SESSION.into(), OptionValue::Str(sealed)),
                None => record.settings.remove(SESSION),
            };
            Ok(())
        })
        .await
    }

    pub async fn bot_file(&self, name: &str) -> Result<Option<PathBuf>, CoreError> {
        if name.contains(['/', '\\']) {
            return Err(ConfigError::from(StoreError::FileName(name.into())).into());
        }
        Ok(self.tasks.store.file(name).await.map_err(ConfigError::from)?)
    }
}

pub(super) fn setting(key: &str) -> Result<SettingSpec, ConfigError> {
    settings().into_iter().find(|s| s.key == key).ok_or_else(|| ConfigError::Unknown(key.into()))
}

fn user_setting(key: &str) -> Result<SettingSpec, ConfigError> {
    setting(key).ok().filter(personal).ok_or_else(|| ConfigError::Unknown(key.into()))
}

const IMPORTED: [&str; 2] = ["BOT_MAX_TASKS", "USER_MAX_TASKS"];

fn personal(spec: &SettingSpec) -> bool {
    spec.scope == Scope::User && spec.runtime_editable() && !IMPORTED.contains(&&*spec.key)
}

#[cfg(test)]
mod tests {
    use rmlx_types::OptionValue;

    use crate::core::tests::{Extra, OWNER, SUDO, USER, actor, setup, setup_on, setup_with};

    #[tokio::test]
    async fn a_setting_needs_its_editor_role_and_a_locked_one_is_never_set() {
        let s = setup_with("BOT_TOKEN = \"123456:topsecretvalue\"").await;
        let (owner, sudo, user) = (actor(OWNER), actor(SUDO), actor(USER));
        let set = |who, key, value| s.core.set_bot_setting(who, None, key, value);
        let int = |n| Some(OptionValue::Int(n));
        let ids = Some(OptionValue::List(vec![OptionValue::Int(105)]));
        assert_eq!(set(&sudo, "SUDO_USERS", ids.clone()).await.unwrap_err().key(), "auth.owner_only");
        set(&owner, "SUDO_USERS", ids).await.unwrap();
        for who in [&owner, &sudo] {
            let token = Some(OptionValue::Str("1:x".into()));
            assert_eq!(set(who, "BOT_TOKEN", token).await.unwrap_err().key(), "core.locked_setting");
        }
        assert_eq!(set(&user, "QUEUE_ALL", int(2)).await.unwrap_err().key(), "auth.sudo_only");
        assert_eq!(
            set(&sudo, "QUEUE_ALL", Some(OptionValue::Bool(true))).await.unwrap_err().key(),
            "core.invalid_value"
        );
        assert_eq!(set(&sudo, "NOPE", int(1)).await.unwrap_err().key(), "core.unknown_setting");
        set(&sudo, "QUEUE_ALL", int(2)).await.unwrap();
        assert_eq!(s.core.bot_setting(&sudo, None, "QUEUE_ALL").await.unwrap(), int(2));
        assert_eq!(s.core.bot_setting(&user, None, "QUEUE_ALL").await.unwrap_err().key(), "auth.sudo_only");

        let shown = format!("{:?}", s.core.bot_settings(&owner, None).await.unwrap());
        assert!(shown.contains("BOT_TOKEN") && !shown.contains("topsecret"), "{shown}");
        let token = s.core.bot_setting(&owner, None, "BOT_TOKEN").await.unwrap();
        assert!(!format!("{token:?}").contains("topsecret"));

        let bn = Some(OptionValue::Str("bn".into()));
        s.core.set_user_setting(&user, None, "DEFAULT_LANG", bn.clone()).await.unwrap();
        assert_eq!(s.core.user_setting(&user, None, "DEFAULT_LANG").await.unwrap(), bn);
        assert_eq!(
            s.core.user_setting(&sudo, None, "DEFAULT_LANG").await.unwrap(),
            Some(OptionValue::Str("en".into()))
        );
        let session = Some(OptionValue::Str("1BVtsOKABu0-any-string".into()));
        let refused = s.core.set_user_setting(&user, None, "USER_SESSION", session).await.unwrap_err();
        assert_eq!(refused.key(), "core.session_vault", "only the vault writes a session");
        let refused = s.core.set_user_setting(&user, None, "QUEUE_ALL", int(9)).await.unwrap_err();
        assert_eq!(refused.key(), "core.unknown_setting");
        let refused = s.core.set_user_setting(&user, None, "USER_MAX_TASKS", int(0)).await.unwrap_err();
        assert_eq!(refused.key(), "core.unknown_setting", "a user can't lift their own task limit");
        for key in ["QUEUE_ALL", "SUDO_USERS", "BOT_TOKEN"] {
            assert_eq!(s.core.user_setting(&user, None, key).await.unwrap_err().key(), "core.unknown_setting");
        }
    }

    #[tokio::test]
    async fn a_pattern_or_core_list_that_cannot_work_is_refused_when_saved() {
        let s = setup().await;
        let owner = actor(OWNER);
        let text = |value: &str| Some(OptionValue::Str(value.into()));
        for (key, good, bad, why) in [
            ("NAME_SWAP", "a:b|c:", "(a:b", "gate.bad_rule"),
            ("MIRROR_NAME_SWAP", "a:b:1:I", "a:b:many", "gate.bad_rule"),
            ("CLONE_FILTERS", "{'mn': '1080p|720p'}", "{'mn': '(1080p'}", "gate.bad_filter"),
        ] {
            s.core.set_user_setting(&owner, None, key, text(good)).await.unwrap();
            s.core.set_bot_setting(&owner, None, key, text(good)).await.unwrap();
            assert_eq!(s.core.set_user_setting(&owner, None, key, text(bad)).await.unwrap_err().key(), why);
            assert_eq!(s.core.set_bot_setting(&owner, None, key, text(bad)).await.unwrap_err().key(), why);
        }
        s.core.set_bot_setting(&owner, None, "FFMPEG_CORES", text("50%")).await.unwrap();
        let refused = s.core.set_bot_setting(&owner, None, "FFMPEG_CORES", text("junk")).await.unwrap_err();
        assert_eq!(refused.key(), "core.invalid_value");
    }

    #[tokio::test]
    async fn a_user_sees_only_that_the_bots_private_values_are_set() {
        let s = setup_with(
            "MEGA_EMAIL = \"bot@mail.test\"\nRCLONE_PATH = \"botremote:secret\"\nGOFILE_TOKEN = \"botkey-9876\"\n\
             YT_DLP_OPTIONS = \"{'proxy': 'http://bot:pw@proxy.test'}\"\nUPLOAD_PATHS = \"{'x': 'botremote:x'}\"\n\
             LEECH_PREFIX = \"@shown\"\nLEECH_SPLIT_SIZE = 5242880",
        )
        .await;
        let (owner, user) = (actor(OWNER), actor(USER));
        let text = |value: &str| Some(OptionValue::Str(value.into()));
        let values = s.core.user_settings(&user, None).await.unwrap();
        for key in ["MEGA_EMAIL", "RCLONE_PATH", "GOFILE_TOKEN", "YT_DLP_OPTIONS", "UPLOAD_PATHS"] {
            let value = values.iter().find(|v| v.key == key).unwrap();
            assert!(value.hidden && !value.own && value.value == text("***"), "{value:?}");
            assert_eq!(s.core.user_setting(&user, None, key).await.unwrap(), text("***"));
        }
        let all = format!("{values:?}");
        for part in ["mail.test", "botremote", "9876", "proxy.test"] {
            assert!(!all.contains(part), "{part}");
        }
        let split = values.iter().find(|v| v.key == "LEECH_SPLIT_SIZE").unwrap();
        assert!(!split.hidden && split.value == Some(OptionValue::Int(5_242_880)));
        assert_eq!(s.core.user_setting(&user, None, "LEECH_PREFIX").await.unwrap(), text("@shown"));
        assert_eq!(s.core.bot_setting(&owner, None, "RCLONE_PATH").await.unwrap(), text("botremote:secret"));
        s.core.set_user_setting(&user, None, "RCLONE_PATH", text("mine:x")).await.unwrap();
        assert_eq!(s.core.user_setting(&user, None, "RCLONE_PATH").await.unwrap(), text("mine:x"));
    }

    #[tokio::test]
    async fn a_value_that_floods_the_bot_is_refused_when_saved() {
        let s = setup().await;
        let owner = actor(OWNER);
        for (key, value, why) in [
            ("LEECH_SPLIT_SIZE", OptionValue::Int(2), "gate.split_too_small"),
            ("THUMBNAIL_LAYOUT", OptionValue::Str("99x99".into()), "gate.bad_layout"),
        ] {
            let value = Some(value);
            assert_eq!(s.core.set_user_setting(&owner, None, key, value.clone()).await.unwrap_err().key(), why);
            assert_eq!(s.core.set_bot_setting(&owner, None, key, value).await.unwrap_err().key(), why);
        }
    }

    #[tokio::test]
    async fn an_ai_key_is_stored_only_with_master_key() {
        let key = || Some(OptionValue::Str("sk-ant-api03-fake-abcd".into()));
        let (owner, user) = (actor(OWNER), actor(USER));
        let s = setup().await;
        let refused = s.core.set_user_setting(&user, None, "AI_API_KEY", key()).await.unwrap_err();
        assert_eq!(refused.key(), "ai.key_needs_master");
        let refused = s.core.set_bot_setting(&owner, None, "AI_API_KEY", key()).await.unwrap_err();
        assert_eq!(refused.key(), "ai.key_needs_master");
        let own = s.core.user_settings(&user, None).await.unwrap();
        assert!(own.iter().any(|v| v.key == "AI_API_KEY" && !v.own && v.value.is_none()), "{own:?}");
        assert_eq!(s.core.bot_setting(&owner, None, "AI_API_KEY").await.unwrap(), None);
        s.core.set_user_setting(&user, None, "AI_API_KEY", None).await.unwrap();

        let s = setup_with(&format!("MASTER_KEY = \"{}\"", "ab".repeat(32))).await;
        s.core.set_user_setting(&user, None, "AI_API_KEY", key()).await.unwrap();
        let shown = s.core.user_setting(&user, None, "AI_API_KEY").await.unwrap();
        assert_eq!(shown, Some(OptionValue::Str("***abcd".into())));
    }

    #[tokio::test]
    async fn bot_file_reads_only_bot_level_files() {
        let s = setup().await;
        s.store.put_file("shortener.txt", b"short.example api-key").await.unwrap();
        let path = s.core.bot_file("shortener.txt").await.unwrap().unwrap();
        assert_eq!(std::fs::read(path).unwrap(), b"short.example api-key");
        assert_eq!(s.core.bot_file("missing.txt").await.unwrap(), None);
        s.store.put_file("users/3/thumb.jpg", b"x").await.unwrap();
        assert!(s.core.bot_file("users/3/thumb.jpg").await.is_err());
    }

    #[tokio::test]
    async fn a_user_key_and_a_bot_key_survive_a_restart() {
        let s = setup().await;
        let owner = actor(OWNER);
        let (lang, queue) = (Some(OptionValue::Str("bn".into())), Some(OptionValue::Int(7)));
        s.core.set_user_setting(&owner, None, "DEFAULT_LANG", lang.clone()).await.unwrap();
        s.core.set_bot_setting(&owner, None, "QUEUE_ALL", queue.clone()).await.unwrap();
        let crate::core::tests::Setup { _dir: dir, store, core, .. } = s;
        drop(core);
        store.close().await;
        let reopened = rmlx_store::open(dir.path(), None, "rmlx").await.unwrap();
        let s = setup_on(dir, reopened, "", vec![], Extra::default()).await;
        assert_eq!(s.core.user_setting(&owner, None, "DEFAULT_LANG").await.unwrap(), lang);
        assert_eq!(s.core.bot_setting(&owner, None, "QUEUE_ALL").await.unwrap(), queue);
    }
}
