//! Stored files copied into a task's folder for one run. `names`, `candidates`: the bot's and user's names per scope;
//! `copy_into`: writes without ever following a link a tool left; `Lookup`: whether files exist at submit;
//! `StoredFiles`: one task's view, the owner's file winning.

use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use async_trait::async_trait;
use rmlx_store::Store;
use rmlx_tools::files;
use rmlx_types::{FileScope, OptionValue, Settings, StoredFile, StoredLookup, TaskError, TaskFiles, UserId};

#[derive(Debug)]
pub(crate) struct StoredFiles {
    pub(crate) store: Arc<dyn Store>,
    pub(crate) owner: UserId,
    pub(crate) folder: PathBuf,
}

pub(crate) fn names(file: StoredFile, user: UserId) -> (Option<&'static str>, Option<String>) {
    match file {
        StoredFile::TokenPickle => (Some("token.pickle"), Some(format!("tokens/{}.pickle", user.0))),
        StoredFile::RcloneConf => (Some("rclone.conf"), Some(format!("rclone/{}.conf", user.0))),
        StoredFile::Accounts => (Some("accounts.zip"), None),
        StoredFile::Cookies => (Some("cookies.txt"), Some(format!("cookies/{}.txt", user.0))),
        StoredFile::Netrc => (Some(".netrc"), None),
        StoredFile::Thumbnail => (None, Some(format!("thumbnails/{}.jpg", user.0))),
    }
}

fn candidates(file: StoredFile, scope: FileScope, user: UserId) -> impl Iterator<Item = String> {
    let (bot, own) = names(file, user);
    let bot = bot.map(str::to_owned);
    let list = match scope {
        FileScope::Own => vec![own],
        FileScope::Bot => vec![bot],
        FileScope::OwnThenBot => vec![own, bot],
    };
    list.into_iter().flatten()
}

fn failed(e: &dyn std::fmt::Display) -> TaskError {
    TaskError::failed("core.unavailable", e.to_string())
}

pub(crate) fn copy_into(folder: &Path, mut from: File, to: &Path) -> io::Result<()> {
    io::copy(&mut from, &mut files::create(folder, to, false)?).map(drop)
}

pub(crate) struct Lookup {
    pub(crate) store: Arc<dyn Store>,
    pub(crate) owner: UserId,
    pub(crate) settings: Option<Arc<dyn Settings>>,
}

#[async_trait]
impl StoredLookup for Lookup {
    async fn exists(&self, file: StoredFile, scope: FileScope) -> Result<bool, TaskError> {
        for name in candidates(file, scope, self.owner) {
            if self.store.file(&name).await.map_err(|e| failed(&e))?.is_some() {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn own_value(&self, key: &str) -> Option<OptionValue> {
        self.settings.as_ref()?.own_value(key)
    }
}

#[async_trait]
impl TaskFiles for StoredFiles {
    async fn copy_in(&self, file: StoredFile, scope: FileScope) -> Result<Option<PathBuf>, TaskError> {
        for name in candidates(file, scope, self.owner) {
            let Some(cached) = self.store.file(&name).await.map_err(|e| failed(&e))? else { continue };
            let (folder, rel) = (self.folder.clone(), Path::new(".stored").join(name.replace('/', "_")));
            let to = rel.clone();
            tokio::task::spawn_blocking(move || {
                std::fs::create_dir_all(&folder)?;
                copy_into(&folder, File::open(cached)?, &to)
            })
            .await
            .map_err(|e| failed(&e))?
            .map_err(|e| failed(&e))?;
            return Ok(Some(self.folder.join(rel)));
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use rmlx_types::{FileScope, StoredFile, StoredLookup, TaskFiles, UserId};

    use super::{Lookup, StoredFiles};

    #[tokio::test]
    async fn the_users_file_wins_and_the_cache_survives_the_copy() {
        let dir = tempfile::tempdir().unwrap();
        let store = rmlx_store::open(dir.path(), None, "rmlx").await.unwrap();
        store.put_file("rclone.conf", b"bot").await.unwrap();
        store.put_file("rclone/7.conf", b"own").await.unwrap();
        let folder = dir.path().join("downloads/1");
        let files = StoredFiles { store: Arc::clone(&store), owner: UserId(7), folder: folder.clone() };

        let copy = files.copy_in(StoredFile::RcloneConf, FileScope::OwnThenBot).await.unwrap().unwrap();
        assert!(copy.starts_with(&folder));
        assert_eq!(std::fs::read(&copy).unwrap(), b"own");
        std::fs::remove_file(&copy).unwrap();
        let bot = files.copy_in(StoredFile::RcloneConf, FileScope::Bot).await.unwrap().unwrap();
        assert_eq!(std::fs::read(bot).unwrap(), b"bot");
        let cached = store.file("rclone/7.conf").await.unwrap().unwrap();
        assert_eq!(std::fs::read(cached).unwrap(), b"own");
        assert_eq!(files.copy_in(StoredFile::Accounts, FileScope::Own).await.unwrap(), None);
        let lookup = Lookup { store: Arc::clone(&store), owner: UserId(8), settings: None };
        assert!(lookup.exists(StoredFile::RcloneConf, FileScope::OwnThenBot).await.unwrap());
        assert!(!lookup.exists(StoredFile::RcloneConf, FileScope::Own).await.unwrap());
    }

    #[tokio::test]
    async fn a_link_left_in_the_folder_is_never_written_through() {
        #[cfg(unix)]
        use std::os::unix::fs::symlink as symlink_file;
        #[cfg(windows)]
        use std::os::windows::fs::symlink_file;

        let dir = tempfile::tempdir().unwrap();
        let store = rmlx_store::open(dir.path(), None, "rmlx").await.unwrap();
        store.put_file("rclone.conf", b"bot").await.unwrap();
        let config = dir.path().join("config.toml");
        std::fs::write(&config, "BOT_TOKEN").unwrap();
        let folder = dir.path().join("downloads/1");
        std::fs::create_dir_all(folder.join(".stored")).unwrap();
        if symlink_file(&config, folder.join(".stored/rclone.conf")).is_err() {
            return;
        }
        let files = StoredFiles { store, owner: UserId(7), folder: folder.clone() };

        if let Ok(Some(copy)) = files.copy_in(StoredFile::RcloneConf, FileScope::Bot).await {
            assert!(std::fs::symlink_metadata(&copy).unwrap().is_file());
            assert_eq!(std::fs::read(copy).unwrap(), b"bot");
        }
        assert_eq!(std::fs::read_to_string(config).unwrap(), "BOT_TOKEN");
    }
}
