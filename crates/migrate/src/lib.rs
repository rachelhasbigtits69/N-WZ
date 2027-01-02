//! The WZML-X importer, which never changes the source database. `wanted`: whether to look for data; `import`: all or
//! nothing, marked started and done; `dry_run`: into a scratch store, leaving RMLX's database unopened; `Job`,
//! `Imported`: inputs and results.

mod adopt;
mod keys;
mod locate;
mod map;
mod marker;
mod report;
mod source;

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use rmlx_engine::access::auth::AuthError;
use rmlx_engine::config::settings::ConfigError;
use rmlx_store::{Store, StoreError};

pub use adopt::adopt;
pub use locate::partition;
pub use report::Report;
pub use source::Wzmlx;

#[derive(Debug, thiserror::Error)]
pub enum MigrateError {
    #[error("the WZML-X data can't be read: {0}")]
    Source(String),
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error(transparent)]
    Config(#[from] ConfigError),
    #[error(transparent)]
    Auth(#[from] AuthError),
    #[cfg(feature = "mongo")]
    #[error(transparent)]
    Mongo(#[from] mongodb::error::Error),
}

#[derive(Debug, Clone, Copy)]
pub struct Job<'a> {
    pub bot: &'a str,
    pub toml: Option<&'a str>,
    pub env: &'a HashMap<String, String>,
    pub force: bool,
}

#[derive(Debug)]
pub struct Imported {
    pub report: Report,
    pub config_toml: Option<String>,
}

pub async fn wanted(store: &dyn Store) -> Result<bool, MigrateError> {
    Ok(match marker::read(store).await? {
        marker::Marker::Done => false,
        marker::Marker::Started => true,
        marker::Marker::Absent => marker::empty(store).await?,
    })
}

pub async fn import(wzmlx: &Wzmlx, store: Arc<dyn Store>, job: &Job<'_>) -> Result<Option<Imported>, MigrateError> {
    let Some(id) = locate::locate(wzmlx, job.bot) else { return Ok(None) };
    match marker::read(&*store).await? {
        marker::Marker::Started => marker::clear(&*store, wzmlx, &id).await?,
        _ if job.force => {}
        marker::Marker::Done => return Ok(None),
        marker::Marker::Absent if !marker::empty(&*store).await? => return Ok(None),
        marker::Marker::Absent => {}
    }
    marker::write(&*store, marker::Marker::Started).await?;
    let imported = map::run(wzmlx, &id, store.clone(), job).await?;
    marker::write(&*store, marker::Marker::Done).await?;
    Ok(Some(imported))
}

pub async fn dry_run(wzmlx: &Wzmlx, job: &Job<'_>, scratch: &Path) -> Result<Option<Report>, MigrateError> {
    let store = rmlx_store::open(scratch, None, "").await?;
    let imported = import(wzmlx, Arc::clone(&store), &Job { force: true, ..*job }).await;
    store.close().await;
    std::fs::remove_dir_all(scratch).map_err(StoreError::from)?;
    Ok(imported?.map(|imported| imported.report))
}
