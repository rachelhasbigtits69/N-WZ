//! Stored user and bot files, checked before storing. `user_file`, `put_user_file`: the caller's own copy;
//! `put_bot_file`: the fixed private-file list, `config.toml` going to disk; `reset_user`: Reset All, keeping roles
//! and blacklist; `jpeg`: a thumbnail sent as another kind of image, converted; `check`: per-kind validation.

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use rmlx_types::options::rclone_conf;
use rmlx_types::{Actor, ChatRef, Role, StoredFile, TaskError, ThumbKind, UserId};

use crate::access::auth::AuthError;
use crate::access::gates::Refusal;
use crate::config::settings::ConfigError;
use crate::core::{Core, CoreError};
use crate::runtime::files::names;

const JPEG: [u8; 3] = [0xFF, 0xD8, 0xFF];

pub const BOT_FILES: &[(&str, Role)] = &[
    ("config.toml", Role::Owner),
    ("token.pickle", Role::Owner),
    ("rclone.conf", Role::Owner),
    ("accounts.zip", Role::Owner),
    ("cookies.txt", Role::Owner),
    (".netrc", Role::Owner),
    ("shortener.txt", Role::Owner),
    ("terabox.txt", Role::Owner),
    ("categories.txt", Role::Sudo),
    ("list_drives.txt", Role::Sudo),
];

impl Core {
    pub async fn user_file(
        &self,
        actor: &Actor,
        chat: Option<ChatRef>,
        file: StoredFile,
    ) -> Result<Option<PathBuf>, CoreError> {
        self.check(actor, &self.ops.get_user_setting, None, chat).await?;
        let name = own_name(file, actor.user)?;
        Ok(self.tasks.store.file(&name).await.map_err(ConfigError::from)?)
    }

    pub async fn put_user_file(
        &self,
        actor: &Actor,
        chat: Option<ChatRef>,
        file: StoredFile,
        bytes: Option<&[u8]>,
    ) -> Result<(), CoreError> {
        self.check(actor, &self.ops.set_user_setting, None, chat).await?;
        let name = own_name(file, actor.user)?;
        let store = &*self.tasks.store;
        match bytes {
            Some(bytes) if file == StoredFile::Thumbnail && !bytes.starts_with(&JPEG) => {
                let image = self.jpeg(actor.user, bytes).await?.map_err(|e| bad(&name, e.to_string()))?;
                store.put_file(&name, &image).await.map_err(ConfigError::from)?;
            }
            Some(bytes) => {
                if file != StoredFile::Thumbnail {
                    check(names(file, UserId(0)).0.unwrap_or_default(), bytes).map_err(|why| bad(&name, why))?;
                }
                store.put_file(&name, bytes).await.map_err(ConfigError::from)?;
            }
            None => store.delete_file(&name).await.map_err(ConfigError::from)?,
        }
        self.audit.record(actor, "user_file", &name, if bytes.is_some() { "stored" } else { "removed" }).await;
        Ok(())
    }

    async fn jpeg(&self, user: UserId, bytes: &[u8]) -> Result<Result<Vec<u8>, TaskError>, CoreError> {
        let Some(media) = &self.tasks.media.thumbnailer else {
            return Ok(Err(TaskError::failed("media.not_an_image", "not a JPEG, and ffmpeg is missing")));
        };
        let (ctx, folder) = self.tool_ctx(user, Arc::new(self.config.user(user).await?));
        let failed = |e: std::io::Error| TaskError::failed("core.unavailable", e.to_string());
        let made = async {
            tokio::fs::create_dir_all(&folder).await.map_err(failed)?;
            tokio::fs::write(folder.join("image"), bytes).await.map_err(failed)?;
            let made = media.thumbnail(Path::new("image"), ThumbKind::Image, &ctx).await?;
            tokio::fs::read(folder.join(made)).await.map_err(failed)
        };
        let made = made.await;
        let _ = tokio::fs::remove_dir_all(&folder).await;
        Ok(made)
    }

    pub async fn put_bot_file(
        &self,
        actor: &Actor,
        chat: Option<ChatRef>,
        name: &str,
        bytes: Option<&[u8]>,
    ) -> Result<(), CoreError> {
        let role = self.check(actor, &self.ops.set_bot_setting, None, chat).await?;
        let Some(&(name, needs)) = BOT_FILES.iter().find(|(n, _)| *n == name) else {
            return Err(CoreError::Refused(Refusal::new("core.unknown_file", &[("file", name.to_owned())])));
        };
        if role < needs {
            return self.refused(actor, "bot_file", None, Err(AuthError::Needs(needs).into())).await;
        }
        match (name, bytes) {
            ("config.toml", None) => return Err(bad(name, "it can't be removed".into())),
            ("config.toml", Some(bytes)) => {
                let text = std::str::from_utf8(bytes).map_err(|_| bad(name, "not text".into()))?;
                let rss = self.rss_wanted();
                self.config.replace_file(text).await.map_err(|e| bad(name, e.to_string()))?;
                self.follow_rss(rss);
            }
            (_, Some(bytes)) => {
                check(name, bytes).map_err(|why| bad(name, why))?;
                self.tasks.store.put_file(name, bytes).await.map_err(ConfigError::from)?;
            }
            (_, None) => self.tasks.store.delete_file(name).await.map_err(ConfigError::from)?,
        }
        self.config.touch();
        self.audit.record(actor, "bot_file", name, if bytes.is_some() { "stored" } else { "removed" }).await;
        Ok(())
    }

    pub async fn reset_user(&self, actor: &Actor, chat: Option<ChatRef>, target: UserId) -> Result<(), CoreError> {
        self.check(actor, &self.ops.set_user_setting, Some(target), chat).await?;
        let records = self.records.lock().await;
        self.edit_user(&records, target, |user| {
            user.settings.retain(|key, _| super::IMPORTED.contains(&key.as_str()));
            Ok(())
        })
        .await?;
        drop(records);
        for file in StoredFile::ALL {
            if let (_, Some(name)) = names(file, target) {
                self.tasks.store.delete_file(&name).await.map_err(ConfigError::from)?;
            }
        }
        self.audit.record(actor, "reset_user", &target.0.to_string(), "ok").await;
        Ok(())
    }
}

fn own_name(file: StoredFile, user: UserId) -> Result<String, CoreError> {
    names(file, user).1.ok_or_else(|| CoreError::Refused(Refusal::new("core.unknown_file", &[])))
}

fn bad(name: &str, why: String) -> CoreError {
    CoreError::Refused(Refusal::new("core.bad_file", &[("file", name.to_owned()), ("why", why)]))
}

fn check(name: &str, bytes: &[u8]) -> Result<(), String> {
    match name {
        "rclone.conf" => rclone_conf::check(text(bytes)?).map_err(|part| format!("{part} isn't allowed")),
        "token.pickle" => {
            let options = serde_pickle::DeOptions::new().keep_restore_state().replace_unresolved_globals();
            match serde_pickle::value_from_slice(bytes, options) {
                Ok(serde_pickle::Value::Dict(_)) => Ok(()),
                _ => Err("not a pickled Credentials object".into()),
            }
        }
        "accounts.zip" => {
            let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|_| "not a zip".to_owned())?;
            for i in 0..zip.len() {
                let entry = zip.by_index_raw(i).map_err(|_| "not a zip".to_owned())?;
                let name = entry.name().map_err(|_| "not a zip".to_owned())?;
                if !entry.is_dir() && !name.ends_with(".json") {
                    return Err(format!("{name} isn't a .json service account"));
                }
            }
            Ok(())
        }
        "cookies.txt" => {
            let lines = text(bytes)?.lines().map(str::trim_end).filter(|l| !l.is_empty());
            let cookies = lines.filter(|l| !l.starts_with('#') || l.starts_with("#HttpOnly_"));
            match cookies.enumerate().find(|(_, l)| l.split('\t').count() != 7) {
                Some((n, _)) => Err(format!("cookie {} isn't a Netscape cookie line", n + 1)),
                None => Ok(()),
            }
        }
        _ => text(bytes).map(drop),
    }
}

fn text(bytes: &[u8]) -> Result<&str, String> {
    std::str::from_utf8(bytes).map_err(|_| "not text".into())
}

#[cfg(test)]
mod tests {
    use rmlx_types::{OptionValue, StoredFile};

    use crate::core::tests::{OWNER, SUDO, USER, actor, setup};

    #[tokio::test]
    async fn a_png_thumbnail_is_stored_converted_and_leaves_no_folder() {
        let s = setup().await;
        let (user, png) = (actor(USER), b"\x89PNG\r\n\x1a\n");
        s.core.put_user_file(&user, None, StoredFile::Thumbnail, Some(png)).await.unwrap();
        let stored = s.core.user_file(&user, None, StoredFile::Thumbnail).await.unwrap().unwrap();
        assert_ne!(std::fs::read(stored).unwrap(), png);
        assert_eq!(std::fs::read_dir(&s.core.tasks.downloads).unwrap().count(), 0);
    }

    #[tokio::test]
    async fn a_local_remote_is_refused_at_upload_and_reset_keeps_the_blacklist() {
        let s = setup().await;
        let user = actor(USER);
        let local = b"[remote]\ntype = local\n";
        let refused = s.core.put_user_file(&user, None, StoredFile::RcloneConf, Some(local)).await.unwrap_err();
        assert_eq!(refused.key(), "core.bad_file");
        let bot = s.core.put_bot_file(&actor(OWNER), None, "rclone.conf", Some(local)).await.unwrap_err();
        assert_eq!(bot.key(), "core.bad_file", "the bot's own rclone.conf gets the same check");
        let drive = b"[gd]\ntype = drive\ntoken = {}\n";
        s.core.put_user_file(&user, None, StoredFile::RcloneConf, Some(drive)).await.unwrap();
        let prefix = Some(OptionValue::Str("@me".into()));
        s.core.set_user_setting(&user, None, "LEECH_PREFIX", prefix).await.unwrap();
        s.core.blacklist(&actor(SUDO), None, user.user, Some(60)).await.unwrap();

        let mut stored = s.store.load::<rmlx_store::User>(user.user.0).await.unwrap().unwrap();
        stored.settings.insert("USER_MAX_TASKS".into(), OptionValue::Int(1));
        s.store.save(&stored).await.unwrap();

        s.core.reset_user(&actor(SUDO), None, user.user).await.unwrap();
        let stored = s.store.load::<rmlx_store::User>(user.user.0).await.unwrap().unwrap();
        let kept: Vec<_> = stored.settings.keys().collect();
        assert!(kept == ["USER_MAX_TASKS"] && stored.blacklist.is_some(), "an imported cap survives: {stored:?}");
        assert_eq!(s.store.file(&format!("rclone/{}.conf", user.user.0)).await.unwrap(), None);
    }
}
