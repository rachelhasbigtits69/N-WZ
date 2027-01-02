//! The core's `Plugins` trait implemented over `Lifecycle`: list, marketplace, install, approve, enable, disable,
//! update, uninstall and settings; the core checks the door and audits.

use std::collections::HashSet;

use async_trait::async_trait;
use rmlx_store::Plugin as Record;
use rmlx_types::{
    ApprovalCard, IndexEntry, InstallFrom, InstalledPlugin, Marketplace, PluginError, PluginSetting, PluginState,
    Plugins,
};

use super::{Error, Lifecycle, approved, approves, card, read_manifest};
use crate::source::Source;

impl From<Error> for PluginError {
    fn from(error: Error) -> Self {
        match error {
            Error::Refused(why) => Self::Refused(why),
            Error::Choose(names) => Self::Choose(names),
            error @ (Error::Http(_) | Error::Failed(_)) => Self::Failed(error.to_string()),
        }
    }
}

#[async_trait]
impl Plugins for Lifecycle {
    async fn list(&self) -> Vec<InstalledPlugin> {
        let records = self.store.load_all::<Record>().await.unwrap_or_else(|e| {
            tracing::error!("plugins: can't read the records: {e}");
            Vec::new()
        });
        let failed = self.failed.lock().map(|failed| failed.clone()).unwrap_or_default();
        records
            .into_iter()
            .map(|record| {
                let manifest = read_manifest(&self.folder(&record.name));
                let state = match (&manifest, failed.get(&record.name)) {
                    (_, Some(why)) if record.enabled => PluginState::Failed(why.clone()),
                    (Err(e), _) => PluginState::Failed(e.to_string()),
                    (Ok(manifest), _) if !approves(&record, manifest) => PluginState::Unapproved,
                    _ if record.enabled => PluginState::Enabled,
                    _ => PluginState::Disabled,
                };
                let (kind, description, author, commands) = manifest.map_or_else(
                    |_| Default::default(),
                    |m| {
                        let commands = m.commands.into_iter().map(|c| c.name).collect();
                        (format!("{:?}", m.kind).to_lowercase(), m.description, m.author, commands)
                    },
                );
                InstalledPlugin {
                    name: record.name,
                    version: record.version,
                    kind,
                    description,
                    author,
                    source: record.source,
                    state,
                    commands,
                }
            })
            .collect()
    }

    async fn marketplace(&self, refresh: bool) -> Result<Marketplace, PluginError> {
        let market = self.sources.market(refresh).await;
        let problems = market.problems.iter().map(|(url, why)| format!("{url}: {why}")).collect();
        let installed: HashSet<String> =
            self.store.load_all::<Record>().await.map_err(Error::from)?.into_iter().map(|r| r.name).collect();
        let entries = market.entries.into_iter().map(|entry| IndexEntry {
            installed: installed.contains(&entry.id),
            id: entry.id,
            name: entry.name,
            version: entry.version,
            author: entry.author,
            description: entry.description,
            icon: entry.icon,
            tags: entry.tags,
            index: entry.index,
        });
        Ok(Marketplace { entries: entries.collect(), problems })
    }

    async fn install(&self, from: InstallFrom, pick: Option<String>) -> Result<ApprovalCard, PluginError> {
        let (source, pick) = match from {
            InstallFrom::Github(spec) => (Source::parse(&spec)?, pick),
            InstallFrom::Url(url) => (Source::Url { url, sha256: None }, pick),
            InstallFrom::Upload(bytes) => (Source::Upload(bytes), pick),
            InstallFrom::Market(id) => {
                let market = self.sources.market(false).await;
                let missing = || Error::Refused(format!("{id} is not in the marketplace"));
                let entry = market.entries.iter().find(|entry| entry.id == id).ok_or_else(missing)?;
                (entry.source()?, pick.or(Some(id)))
            }
        };
        Ok(Lifecycle::install(self, &source, pick.as_deref()).await?)
    }

    async fn card(&self, name: &str) -> Result<ApprovalCard, PluginError> {
        let record = self.record(name).await?;
        Ok(card(&read_manifest(&self.folder(name))?, &approved(&record)?))
    }

    async fn approve(&self, name: &str) -> Result<(), PluginError> {
        Ok(Lifecycle::approve(self, name).await?)
    }

    async fn enable(&self, name: &str) -> Result<(), PluginError> {
        Ok(Lifecycle::enable(self, name).await?)
    }

    async fn disable(&self, name: &str) -> Result<(), PluginError> {
        Ok(Lifecycle::disable(self, name).await?)
    }

    async fn update(&self, name: &str) -> Result<ApprovalCard, PluginError> {
        Ok(Lifecycle::update(self, name).await?)
    }

    async fn uninstall(&self, name: &str) -> Result<(), PluginError> {
        Ok(Lifecycle::uninstall(self, name).await?)
    }

    async fn settings(&self, name: &str) -> Result<Vec<PluginSetting>, PluginError> {
        Ok(Lifecycle::settings(self, name).await?)
    }

    async fn set_setting(&self, name: &str, key: &str, value: Option<String>) -> Result<(), PluginError> {
        Ok(Lifecycle::set_setting(self, name, key, value.as_deref()).await?)
    }
}
