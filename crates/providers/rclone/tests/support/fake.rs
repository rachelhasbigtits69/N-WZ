//! Test support for the fake `rclone`. `rclone`: the downloader on it; `Stored`: stored configs and accounts; `zip`:
//! builds `accounts.zip`; `With`: settings; `ctx`: task context; `bytes`: expected file content; `OnFake`: downloader
//! for the contract suite.

#![expect(clippy::unwrap_used, reason = "a helper fails the test as a #[test] would")]

use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;

use async_trait::async_trait;
use rmlx_provider_rclone::Rclone;
use rmlx_testkit::Env;
use rmlx_types::{
    Accept, DownloadJob, Downloaded, Downloader, EngineHint, FileScope, OptionValue, Provider, Settings, Source,
    StoredFile, TaskCtx, TaskError, TaskFiles,
};

pub fn rclone() -> Rclone {
    Rclone::new(PathBuf::from(env!("CARGO_BIN_EXE_fake-rclone")))
}

#[derive(Debug, Default, Clone)]
pub struct Stored {
    pub folder: PathBuf,
    pub own: Option<String>,
    pub bot: Option<String>,
    pub accounts: Option<Vec<u8>>,
}

#[async_trait]
impl TaskFiles for Stored {
    async fn copy_in(&self, file: StoredFile, scope: FileScope) -> Result<Option<PathBuf>, TaskError> {
        let (name, body) = match (file, scope) {
            (StoredFile::RcloneConf, FileScope::Own) => ("rclone_7.conf", self.own.clone().map(String::into_bytes)),
            (StoredFile::RcloneConf, _) => ("rclone.conf", self.bot.clone().map(String::into_bytes)),
            (StoredFile::Accounts, FileScope::Bot) => ("accounts.zip", self.accounts.clone()),
            _ => return Ok(None),
        };
        let Some(body) = body else { return Ok(None) };
        let path = self.folder.join(".stored").join(name);
        let written = std::fs::create_dir_all(self.folder.join(".stored")).and_then(|()| std::fs::write(&path, body));
        written.map_err(|e| TaskError::failed("core.unavailable", e.to_string()))?;
        Ok(Some(path))
    }
}

pub fn zip(accounts: &[(&str, &str)]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, body) in accounts {
        zip.start_file(format!("accounts/{name}"), zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(body.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

pub struct With(pub Vec<(&'static str, OptionValue)>);

impl Settings for With {
    fn get(&self, key: &str) -> Option<OptionValue> {
        self.0.iter().find(|(k, _)| *k == key).map(|(_, v)| v.clone())
    }
}

pub fn ctx(env: &Env, stored: Stored) -> TaskCtx {
    TaskCtx { files: Arc::new(Stored { folder: env.folder(), ..stored }), ..env.ctx() }
}

pub fn bytes(size: u64) -> Vec<u8> {
    (0..size).map(|i| u8::try_from(i % 251).unwrap()).collect()
}

pub struct OnFake {
    pub stored: Stored,
}

impl Provider for OnFake {
    fn id(&self) -> &str {
        "rclone"
    }
}

#[async_trait]
impl Downloader for OnFake {
    fn accepts(&self, source: &Source, hint: &EngineHint) -> Accept {
        rclone().accepts(source, hint)
    }

    async fn download(&self, job: &DownloadJob, ctx: &TaskCtx) -> Result<Downloaded, TaskError> {
        let ctx =
            TaskCtx { files: Arc::new(Stored { folder: ctx.folder.clone(), ..self.stored.clone() }), ..ctx.clone() };
        rclone().download(job, &ctx).await
    }
}
