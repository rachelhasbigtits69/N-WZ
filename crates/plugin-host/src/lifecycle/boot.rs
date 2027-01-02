//! Loads every enabled plugin at start, keeping each failure with its reason. `boot`: clears leftover staging, loads
//! with approved permissions; `undo`: first puts back the version and data of an update that a crash cut off; `start`:
//! one plugin; `restore`: refetches missing files, which must be the very component installed.

use std::fs;

use rmlx_store::Plugin as Record;

use super::{Error, Lifecycle, STAGING, approved, read_manifest, sha256_of, swap, unswap};
use crate::grants::Grants;
use crate::runtime::{Limits, Plugin, WASM};
use crate::source::Source;

#[derive(Debug, Default)]
pub struct Booted {
    pub loaded: Vec<Plugin>,
    pub failed: Vec<(String, String)>,
}

impl Lifecycle {
    pub async fn boot(&self, limits: Limits) -> Booted {
        let mut booted = Booted::default();
        let records = match self.store.load_all::<Record>().await {
            Ok(records) => records,
            Err(e) => {
                tracing::error!("plugins: can't read the records: {e}");
                return booted;
            }
        };
        self.undo(&records);
        let _ = fs::remove_dir_all(self.root.join(STAGING));
        for record in records.into_iter().filter(|record| record.enabled) {
            match self.start(&record, limits).await {
                Ok(plugin) => booted.loaded.push(plugin),
                Err(e) => {
                    tracing::warn!("plugin {} didn't load: {e}", record.name);
                    booted.failed.push((record.name, e.to_string()));
                }
            }
        }
        if let Ok(mut failed) = self.failed.lock() {
            *failed = booted.failed.iter().cloned().collect();
        }
        booted
    }

    fn undo(&self, records: &[Record]) {
        for stage in fs::read_dir(self.root.join(STAGING)).into_iter().flatten().flatten() {
            let old = stage.path().join("old");
            let Ok(manifest) = read_manifest(&old) else { continue };
            let Some(record) = records.iter().find(|record| record.name == manifest.name) else { continue };
            let folder = self.folder(&record.name);
            if sha256_of(&folder).ok().as_ref() != Some(&record.sha256) {
                tracing::warn!("plugin {}: an update that didn't finish is undone", record.name);
                unswap(&stage.path().join("plugin"), &folder, &old);
            }
        }
    }

    async fn start(&self, record: &Record, limits: Limits) -> Result<Plugin, Error> {
        let folder = self.folder(&record.name);
        if !folder.join(WASM).is_file() {
            self.restore(record).await?;
        }
        let manifest = read_manifest(&folder)?;
        let grants = Grants::new(&manifest, &approved(record)?)
            .map_err(|p| Error::Refused(format!("{p} is approved but the plugin doesn't ask for it")))?;
        self.load(&folder, &manifest, grants, limits).await
    }

    async fn restore(&self, record: &Record) -> Result<(), Error> {
        let stage = self.stage()?;
        let source = Source::parse(&record.source)?;
        self.sources.fetch(&source, Some(&record.name), stage.path()).await?;
        let staged = stage.path().join("plugin");
        let got = sha256_of(&staged)?;
        if got != record.sha256 {
            return Err(Error::Refused(format!(
                "the fetched plugin's sha256 {got} isn't the installed {}",
                record.sha256
            )));
        }
        Ok(swap(&staged, &self.folder(&record.name), &stage.path().join("old"))?)
    }
}
