//! Self-update: a newer release from `UPDATE_URL` with signed `SHA256SUMS`, swapped in keeping `rmlx.bak`; off in
//! containers. `SelfUpdate`: implements `Updater`; `url`: a file's address, none when the setting is empty; `release`:
//! nothing is read before the signature checks; `download`: fetch and verify; `version_of`: asks a binary;
//! `rollback`: goes back one.

mod archive;
mod fetch;
mod key;
mod release;
mod swap;
#[cfg(test)]
mod tests;

use std::cmp::Ordering;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use rmlx_net::{Client, Url};
use rmlx_tools::process::Run;
use rmlx_types::{Check, OptionValue, Role, Settings, UpdateError, Updater};
use semver::Version;

const IN_CONTAINER: &str = "update.in_container";
const NO_SOURCE: &str = "update.no_source";
const ASSET_CAP: u64 = 200 << 20;
const BIN: &str = if cfg!(windows) { "rmlx.exe" } else { "rmlx" };

type Answer = Pin<Box<dyn Future<Output = Option<String>> + Send>>;
type Probe = Arc<dyn Fn(PathBuf) -> Answer + Send + Sync>;

pub(crate) struct SelfUpdate {
    settings: Arc<dyn Settings>,
    client: Client,
    key: String,
    running: Version,
    target: &'static str,
    exe: PathBuf,
    container: bool,
    probe: Probe,
}

impl std::fmt::Debug for SelfUpdate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SelfUpdate").field("running", &self.running).field("exe", &self.exe).finish_non_exhaustive()
    }
}

impl SelfUpdate {
    pub(crate) fn new(settings: Arc<dyn Settings>, container: bool) -> anyhow::Result<Self> {
        Ok(Self {
            settings,
            client: Client::guarded(Role::Owner, false)?,
            key: key::KEY.to_owned(),
            running: Version::parse(env!("CARGO_PKG_VERSION"))?,
            target: env!("RMLX_TARGET"),
            exe: std::env::current_exe()?,
            container,
            probe: probe(),
        })
    }

    fn url(&self, name: &str) -> Result<Url, UpdateError> {
        let base = match self.settings.get("UPDATE_URL") {
            Some(OptionValue::Str(base)) if !base.trim().is_empty() => base,
            _ => return Err(UpdateError::Off(NO_SOURCE)),
        };
        let base = if base.ends_with('/') { base } else { format!("{base}/") };
        Url::parse(&base).and_then(|url| url.join(name)).map_err(|_| UpdateError::Fetch)
    }

    async fn release(&self) -> Result<release::Release, UpdateError> {
        if self.container {
            return Err(UpdateError::Off(IN_CONTAINER));
        }
        let sums = fetch::small(&self.client, self.url("SHA256SUMS")?).await?;
        let signature = fetch::small(&self.client, self.url("SHA256SUMS.minisig")?).await?;
        release::verify(&self.key, &sums, &signature)
    }

    async fn download(&self, release: &release::Release) -> Result<(), UpdateError> {
        let (name, sum) = release.pick(self.target, cfg!(feature = "mega")).ok_or(UpdateError::NoAsset)?;
        let download = self.exe.with_extension("download");
        let got = fetch::to_file(&self.client, self.url(&name)?, &download, ASSET_CAP).await;
        let extracted = match got {
            Ok(hash) if hash == sum => {
                let (from, to, zip) = (download.clone(), self.exe.with_extension("new"), name.ends_with(".zip"));
                tokio::task::spawn_blocking(move || archive::extract(&from, zip, &to, ASSET_CAP))
                    .await
                    .unwrap_or(Err(UpdateError::Archive))
            }
            Ok(_) => Err(UpdateError::Checksum),
            Err(e) => Err(e),
        };
        let _ = tokio::fs::remove_file(&download).await;
        extracted
    }
}

#[async_trait]
impl Updater for SelfUpdate {
    async fn check(&self) -> Result<Check, UpdateError> {
        let release = match self.release().await {
            Err(UpdateError::Off(key)) => return Ok(Check::Off(key)),
            release => release?,
        };
        match release.version.cmp(&self.running) {
            Ordering::Greater => Ok(Check::Available(release.version.to_string())),
            Ordering::Equal => Ok(Check::UpToDate),
            Ordering::Less => Err(UpdateError::Older),
        }
    }

    async fn install(&self, version: &str) -> Result<(), UpdateError> {
        let release = self.release().await?;
        if release.version <= self.running {
            return Err(UpdateError::Older);
        }
        if release.version.to_string() != version {
            return Err(UpdateError::Fetch);
        }
        self.download(&release).await?;
        swap::install(&self.exe, version, &self.probe).await
    }
}

fn probe() -> Probe {
    Arc::new(|exe: PathBuf| -> Answer { Box::pin(version_of(exe)) })
}

pub(crate) async fn rollback(data: &Path) -> anyhow::Result<bool> {
    swap::rollback(&std::env::current_exe()?, data, &probe()).await
}

async fn version_of(exe: PathBuf) -> Option<String> {
    let dir = exe.parent().map(Path::to_owned)?;
    let run = Run { args: vec!["--version".into()], timeout: Some(Duration::from_secs(10)), ..Run::new(&exe, dir) };
    let mut out = String::new();
    let finished = rmlx_tools::process::run(run, |line| out.push_str(line)).await.ok()?;
    finished.status.success().then_some(out)
}
