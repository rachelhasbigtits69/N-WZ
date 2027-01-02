//! Service accounts for the bot's Drive remotes. `wanted`: whether they apply; `Accounts::prepare`: builds a temporary
//! config from `accounts.zip`, deleted on drop; `remote`, `switch`, `rotate`: move to the next account on rate limits.

use std::future::Future;
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};

use rmlx_tools::files;
use rmlx_types::{FileScope, OptionValue, StoredFile, TaskCtx, TaskError};

use crate::config::{Config, Target};
use crate::progress::Ran;

pub(crate) const RATE_LIMIT: &str = "RATE_LIMIT_EXCEEDED";
const FOLDER: &str = ".stored/rclone_sa";

#[derive(Debug)]
pub(crate) struct Accounts {
    pub config: PathBuf,
    count: usize,
    index: usize,
    tried: usize,
}

#[must_use]
pub(crate) fn wanted(ctx: &TaskCtx, config: &Config, target: &Target) -> bool {
    ctx.settings.get("USE_SERVICE_ACCOUNTS") == Some(OptionValue::Bool(true))
        && config.get(&target.remote, "type") == Some("drive")
}

impl Accounts {
    pub async fn prepare(ctx: &TaskCtx, config: &Config, target: &Target) -> Result<Option<Self>, TaskError> {
        let remote = &target.remote;
        if target.own || !wanted(ctx, config, target) || config.get(remote, "service_account_file").is_some() {
            return Ok(None);
        }
        let Some((option, id)) = ["team_drive", "root_folder_id"]
            .into_iter()
            .find_map(|key| config.get(remote, key).filter(|v| !v.is_empty()).map(|v| (key, v.to_owned())))
        else {
            return Ok(None);
        };
        let Some(zip) = ctx.files.copy_in(StoredFile::Accounts, FileScope::Bot).await? else { return Ok(None) };
        let folder = ctx.folder.join(FOLDER);
        let mut accounts = Self { config: folder.join("accounts.conf"), count: 0, index: 0, tried: 1 };
        let read = tokio::fs::read(&zip).await;
        _ = tokio::fs::remove_file(&zip).await;
        let unzip = |bytes: Vec<u8>| extract(&bytes, &folder);
        let paths = read.map_err(|e| e.to_string()).and_then(unzip).map_err(|e| bad_accounts(&e))?;
        if paths.is_empty() {
            return Err(bad_accounts("No service account files found"));
        }
        tokio::fs::write(&accounts.config, sections(&paths, option, &id))
            .await
            .map_err(|e| bad_accounts(&e.to_string()))?;
        accounts.count = paths.len();
        accounts.index = usize::try_from(rand_u64() % paths.len() as u64).unwrap_or(0);
        tracing::info!(remote = %accounts.remote(), "transfer with a service account");
        Ok(Some(accounts))
    }

    #[must_use]
    pub fn remote(&self) -> String {
        format!("sa{:03}", self.index)
    }

    pub fn switch(&mut self) -> bool {
        if self.tried >= self.count {
            tracing::info!(tried = self.tried, "every service account was tried");
            return false;
        }
        (self.index, self.tried) = ((self.index + 1) % self.count, self.tried + 1);
        tracing::info!(remote = %self.remote(), "switching service account");
        true
    }
}

impl Drop for Accounts {
    fn drop(&mut self) {
        if let Some(folder) = self.config.parent() {
            _ = std::fs::remove_dir_all(folder);
        }
    }
}

pub(crate) async fn rotate<F, Fut>(
    mut accounts: Option<&mut Accounts>,
    remote: &str,
    mut attempt: F,
) -> Result<Ran, TaskError>
where
    F: FnMut(String) -> Fut,
    Fut: Future<Output = Result<Ran, TaskError>>,
{
    loop {
        let name = accounts.as_deref().map_or_else(|| remote.to_owned(), Accounts::remote);
        let ran = attempt(name).await?;
        if ran.ok || !ran.stderr.contains(RATE_LIMIT) {
            return Ok(ran);
        }
        if !accounts.as_deref_mut().is_some_and(Accounts::switch) {
            return Ok(ran);
        }
    }
}

fn sections(paths: &[PathBuf], option: &str, id: &str) -> String {
    paths
        .iter()
        .enumerate()
        .map(|(i, path)| {
            let file = path.display();
            format!("[sa{i:03}]\ntype = drive\nscope = drive\nservice_account_file = {file}\n{option} = {id}\n\n")
        })
        .collect()
}

fn extract(bytes: &[u8], folder: &Path) -> Result<Vec<PathBuf>, String> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(folder).map_err(|e| e.to_string())?;
    let mut paths = Vec::new();
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(|e| e.to_string())?;
        let name = entry.name().map_err(|e| e.to_string())?.rsplit('/').next().unwrap_or_default().to_owned();
        if !entry.is_file() || !name.ends_with(".json") {
            continue;
        }
        let mut body = Vec::new();
        entry.read_to_end(&mut body).map_err(|e| e.to_string())?;
        let path = folder.join(files::name(&name));
        std::fs::write(&path, body).map_err(|e| e.to_string())?;
        paths.push(path);
    }
    paths.sort();
    paths.dedup();
    Ok(paths)
}

fn bad_accounts(error: &str) -> TaskError {
    TaskError::with_args("dl_rclone.no_accounts", &[("error", error)], error)
}

fn rand_u64() -> u64 {
    use std::hash::{BuildHasher, RandomState};
    RandomState::new().hash_one(std::time::SystemTime::now())
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::sections;

    #[test]
    fn one_section_per_account_file() {
        let paths = [PathBuf::from("/t/a.json"), PathBuf::from("/t/b.json")];
        assert_eq!(
            sections(&paths, "team_drive", "0AB"),
            "[sa000]\ntype = drive\nscope = drive\nservice_account_file = /t/a.json\nteam_drive = 0AB\n\n\
             [sa001]\ntype = drive\nscope = drive\nservice_account_file = /t/b.json\nteam_drive = 0AB\n\n"
        );
    }
}
