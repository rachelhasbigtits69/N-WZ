//! Plugin install, settings, update, uninstall and boot; each takes effect at restart. `Error`: refusals and failures;
//! `Lifecycle`: plugins folder plus store; `stage`: temporary staging folder; `compile`, `load`: off the async
//! threads; `swap`: puts a staged version in place, keeping the plugin's data; `read_manifest`,
//! `approved`, `approves`, `sha256_of`: record and permission checks.

mod boot;
mod defaults;
mod install;
mod seam;
mod settings;
mod uninstall;
mod update;

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

pub use boot::Booted;
use install::card;
use rmlx_plugin_api::manifest::{Manifest, Permission};
use rmlx_store::{Plugin as Record, Store, StoreError};
use rmlx_tools::registry::Registry;
use semver::Version;
use tempfile::TempDir;

use crate::grants::Grants;
use crate::runtime::{DATA, Limits, Plugin, Runtime, WASM};
use crate::source::Sources;

pub(crate) const MANIFEST: &str = "plugin.toml";
const STAGING: &str = ".staging";

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Refused(String),
    #[error("the source holds several plugins: {}", .0.join(", "))]
    Choose(Vec<String>),
    #[error("download failed with HTTP {0}")]
    Http(u16),
    #[error("{0}")]
    Failed(String),
}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        Self::Failed(error.to_string())
    }
}

impl From<StoreError> for Error {
    fn from(error: StoreError) -> Self {
        Self::Failed(error.to_string())
    }
}

impl From<rmlx_net::Error> for Error {
    fn from(error: rmlx_net::Error) -> Self {
        match error {
            rmlx_net::Error::Refused(refused) => Self::Refused(refused.to_string()),
            error => Self::Failed(error.to_string()),
        }
    }
}

impl From<reqwest::Error> for Error {
    fn from(error: reqwest::Error) -> Self {
        Self::Failed(error.without_url().to_string())
    }
}

#[derive(Debug)]
pub struct Lifecycle {
    pub root: PathBuf,
    pub store: Arc<dyn Store>,
    pub runtime: Arc<Runtime>,
    pub sources: Sources,
    pub tools: Arc<Registry>,
    pub reserved: Vec<String>,
    pub bot: Version,
    pub failed: Mutex<BTreeMap<String, String>>,
}

impl Lifecycle {
    fn folder(&self, name: &str) -> PathBuf {
        self.root.join(name)
    }

    fn stage(&self) -> Result<TempDir, Error> {
        let staging = self.root.join(STAGING);
        fs::create_dir_all(&staging)?;
        Ok(tempfile::Builder::new().tempdir_in(staging)?)
    }

    async fn record(&self, name: &str) -> Result<Record, Error> {
        let missing = || Error::Refused(format!("{name} is not installed"));
        self.store.load::<Record>(name).await?.ok_or_else(missing)
    }

    async fn compile(&self, folder: &Path, manifest: &Manifest) -> Result<(), Error> {
        let (runtime, folder, kind) = (Arc::clone(&self.runtime), folder.to_owned(), manifest.kind);
        tokio::task::spawn_blocking(move || runtime.compile(&folder, kind))
            .await
            .map_err(|e| Error::Failed(e.to_string()))?
            .map_err(|e| Error::Refused(format!("{} doesn't compile: {e:#}", manifest.name)))
    }

    async fn load(&self, folder: &Path, manifest: &Manifest, grants: Grants, limits: Limits) -> Result<Plugin, Error> {
        let (runtime, folder, manifest) = (Arc::clone(&self.runtime), folder.to_owned(), manifest.clone());
        let name = manifest.name.clone();
        tokio::task::spawn_blocking(move || runtime.load(&folder, manifest, grants, limits))
            .await
            .map_err(|e| Error::Failed(e.to_string()))?
            .map_err(|e| Error::Refused(format!("{name} doesn't load: {e:#}")))
    }
}

fn swap(staged: &Path, folder: &Path, old: &Path) -> io::Result<()> {
    if folder.exists() {
        fs::rename(folder, old)?;
    }
    let data = old.join(DATA);
    let swapped = if data.exists() { fs::rename(&data, staged.join(DATA)) } else { Ok(()) };
    let swapped = swapped.and_then(|()| fs::rename(staged, folder));
    if swapped.is_err() {
        unswap(staged, folder, old);
    }
    swapped
}

fn unswap(staged: &Path, folder: &Path, old: &Path) {
    let _ = fs::rename(folder, staged);
    let _ = fs::rename(staged.join(DATA), old.join(DATA));
    let _ = fs::rename(old, folder);
}

fn read_manifest(folder: &Path) -> Result<Manifest, Error> {
    let text = fs::read_to_string(folder.join(MANIFEST))?;
    Manifest::parse(&text).map_err(|e| Error::Refused(format!("{MANIFEST}: {e}")))
}

fn approved(record: &Record) -> Result<Vec<Permission>, Error> {
    record.permissions.iter().map(|p| p.parse().map_err(Error::Refused)).collect()
}

fn approves(record: &Record, manifest: &Manifest) -> bool {
    manifest.permissions.iter().all(|wanted| record.permissions.iter().any(|p| *p == wanted.to_string()))
}

fn sha256_of(folder: &Path) -> Result<String, Error> {
    Ok(crate::source::sha256(&fs::read(folder.join(WASM))?))
}
