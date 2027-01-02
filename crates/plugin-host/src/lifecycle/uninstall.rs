//! Uninstalls a plugin leaving nothing behind: `uninstall` removes folder, `kv` rows and last the record, so a partial
//! failure can be retried.

use std::{fs, io};

use rmlx_store::Plugin as Record;

use super::{Error, Lifecycle};

impl Lifecycle {
    pub async fn uninstall(&self, name: &str) -> Result<(), Error> {
        let record = self.record(name).await?;
        match fs::remove_dir_all(self.folder(&record.name)) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e.into()),
            _ => {}
        }
        self.store.clear_plugin_kv(&record.name).await?;
        self.store.remove::<Record>(&record.name).await?;
        if let Ok(mut failed) = self.failed.lock() {
            failed.remove(&record.name);
        }
        Ok(())
    }
}
