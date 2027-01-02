//! Plugins every bot gets once. `add_default`: installs one at the first start and turns it on, remembering it so an
//! owner who removes it doesn't get it back; `harmless`: only named sites and its own folder are approved unasked.

use rmlx_plugin_api::manifest::Permission;
use rmlx_store::{Plugin as Record, PluginKv};
use tracing::warn;

use super::{Error, Lifecycle, read_manifest};
use crate::source::Source;

const GIVEN: &str = ".defaults";

fn harmless(permission: &Permission) -> bool {
    match permission {
        Permission::Net(site) => site != "*",
        Permission::FsPluginData => true,
        _ => false,
    }
}

impl Lifecycle {
    pub async fn add_default(&self, source: &Source, name: &str) -> Result<bool, Error> {
        let given = PluginKv { plugin: GIVEN.into(), key: name.into(), value: String::new() };
        if self.store.load::<PluginKv>(format!("{GIVEN}:{name}")).await?.is_some() {
            return Ok(false);
        }
        let new = self.store.load::<Record>(name).await?.is_none();
        if new {
            self.install(source, Some(name)).await?;
            if read_manifest(&self.folder(name))?.permissions.iter().all(harmless) {
                self.approve(name).await?;
                self.enable(name).await?;
            } else {
                warn!(plugin = name, "asks for more than named sites, so it waits for the owner in /plugins");
            }
        }
        self.store.save(&given).await?;
        Ok(new)
    }
}
