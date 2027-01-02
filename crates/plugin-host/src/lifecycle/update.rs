//! Updates a plugin from its recorded source: `update` swaps the folder only once the new version compiles,
//! keeping the plugin's data; newly asked permissions leave it disabled until approved.

use rmlx_types::ApprovalCard;

use super::{Error, Lifecycle, approved, card, sha256_of, swap, unswap};
use crate::source::Source;

impl Lifecycle {
    pub async fn update(&self, name: &str) -> Result<ApprovalCard, Error> {
        let mut record = self.record(name).await?;
        let stage = self.stage()?;
        let manifest = self.sources.fetch(&Source::parse(&record.source)?, Some(name), stage.path()).await?;
        self.check(&manifest).await?;
        let staged = stage.path().join("plugin");
        self.compile(&staged, &manifest).await?;
        record.permissions.retain(|p| manifest.permissions.iter().any(|wanted| wanted.to_string() == *p));
        let card = card(&manifest, &approved(&record)?);
        record.enabled &= card.asks.iter().all(|ask| ask.granted);
        record.version = manifest.version.to_string();
        record.sha256 = sha256_of(&staged)?;

        let folder = self.folder(name);
        let old = stage.path().join("old");
        swap(&staged, &folder, &old)?;
        if let Err(e) = self.store.save(&record).await {
            unswap(&staged, &folder, &old);
            return Err(e.into());
        }
        Ok(card)
    }
}
