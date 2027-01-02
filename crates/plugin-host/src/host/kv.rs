//! The `kv` import: the plugin's own text values, keyed `<plugin>:<key>`, under a byte quota. `get`, `set`, `delete`:
//! the calls; `usage`, `size`: bytes counted against the quota; size check and write happen under one lock.

use rmlx_plugin_api::host::kv;
use rmlx_plugin_api::host::types::{Error, ErrorKind};
use rmlx_store::{PluginKv, StoreError};

use super::{Shared, State, error, failed};

type Answer<T> = wasmtime::Result<Result<T, Error>>;

impl kv::Host for State {
    async fn get(&mut self, key: String) -> Answer<Option<String>> {
        Ok(row(&self.plugin, &key).await.map(|row| row.map(|row| row.value)))
    }

    async fn set(&mut self, key: String, value: String) -> Answer<()> {
        Ok(set(&self.plugin, key, value).await)
    }

    async fn delete(&mut self, key: String) -> Answer<()> {
        Ok(delete(&self.plugin, &key).await)
    }
}

async fn set(plugin: &Shared, key: String, value: String) -> Result<(), Error> {
    let mut used = plugin.kv.lock().await;
    let total = match *used {
        Some(total) => total,
        None => usage(plugin).await?,
    };
    let old = row(plugin, &key).await?.map_or(0, |row| size(&row));
    let row = PluginKv { plugin: plugin.manifest.name.clone(), key, value };
    let new = total.saturating_sub(old) + size(&row);
    *used = Some(total);
    if new > plugin.limits.kv {
        let full = format!("the plugin's storage would pass {} bytes", plugin.limits.kv);
        return Err(error(ErrorKind::TooLarge, "plugin_kv_full", full));
    }
    plugin.store.save(&row).await.map_err(store)?;
    *used = Some(new);
    Ok(())
}

async fn delete(plugin: &Shared, key: &str) -> Result<(), Error> {
    let mut used = plugin.kv.lock().await;
    if let Some(old) = row(plugin, key).await? {
        plugin.store.remove::<PluginKv>(format!("{}:{key}", plugin.manifest.name)).await.map_err(store)?;
        *used = used.map(|total| total.saturating_sub(size(&old)));
    }
    Ok(())
}

async fn row(plugin: &Shared, key: &str) -> Result<Option<PluginKv>, Error> {
    plugin.store.load::<PluginKv>(format!("{}:{key}", plugin.manifest.name)).await.map_err(store)
}

async fn usage(plugin: &Shared) -> Result<usize, Error> {
    let rows = plugin.store.load_all::<PluginKv>().await.map_err(store)?;
    Ok(rows.iter().filter(|row| row.plugin == plugin.manifest.name).map(size).sum())
}

fn size(row: &PluginKv) -> usize {
    row.key.len() + row.value.len()
}

fn store(e: StoreError) -> Error {
    failed(format!("plugin storage: {e}"))
}
