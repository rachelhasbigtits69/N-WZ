//! qBittorrent's search plugins. `plugin_urls`: `SEARCH_PLUGINS` limited to http and https; `sites`: keeps them
//! installed and lists them; `search`, `finished`: run one search with a time limit and result cap.

use std::time::Duration;

use async_trait::async_trait;
use rmlx_types::{Hit, Query, QueryMode, Search, SearchKind, Settings, TaskError};

use crate::api::{Api, SearchResult};
use crate::{Qbit, failed};

const LIMIT: u32 = 300;
const POLL: Duration = Duration::from_millis(500);
const INSTALL_POLLS: usize = 20;
const SEARCH_LIMIT: Duration = Duration::from_secs(60);

fn plugin_urls(settings: &dyn Settings) -> Vec<String> {
    let Some(rmlx_types::OptionValue::List(items)) = settings.get("SEARCH_PLUGINS") else { return Vec::new() };
    let mut urls = Vec::new();
    for item in items {
        let rmlx_types::OptionValue::Str(url) = item else { continue };
        match url::Url::parse(&url) {
            Ok(parsed) if matches!(parsed.scheme(), "http" | "https") => urls.push(url),
            _ => tracing::warn!(url = %url, "SEARCH_PLUGINS: dropped"),
        }
    }
    urls
}

fn hit(result: SearchResult) -> Hit {
    let magnet = result.file_url.starts_with("magnet:").then(|| result.file_url.clone());
    Hit {
        name: result.file_name,
        link: result.file_url,
        page: (!result.descr_link.is_empty()).then_some(result.descr_link),
        size: u64::try_from(result.file_size).ok(),
        seeders: u32::try_from(result.nb_seeders).ok(),
        leechers: u32::try_from(result.nb_leechers).ok(),
        magnet,
        ..Hit::default()
    }
}

impl Qbit {
    async fn finished(&self, api: &Api, id: u64) -> Result<Vec<Hit>, TaskError> {
        let deadline = tokio::time::Instant::now() + SEARCH_LIMIT;
        while api.search_running(id).await.map_err(failed)? {
            if tokio::time::Instant::now() >= deadline {
                tracing::warn!("qBittorrent search {id} still running after {SEARCH_LIMIT:?}");
                break;
            }
            tokio::time::sleep(POLL).await;
        }
        let results = api.search_results(id, LIMIT).await.map_err(failed)?;
        Ok(results.results.into_iter().map(hit).collect())
    }
}

#[async_trait]
impl Search for Qbit {
    fn kinds(&self) -> &[SearchKind] {
        &[SearchKind::Torrent]
    }

    async fn sites(&self) -> Result<Vec<String>, TaskError> {
        let urls = plugin_urls(self.daemon.settings());
        if urls.is_empty() {
            return Err(failed("no search plugins: set SEARCH_PLUGINS"));
        }
        let api = self.daemon.connect().await?.api;
        let mut installed = self.plugins.lock().await;
        if *installed != urls {
            let old = api.search_plugins().await.map_err(failed)?;
            if !old.is_empty() {
                api.uninstall_plugins(&old).await.map_err(failed)?;
            }
            api.install_plugins(&urls).await.map_err(failed)?;
            *installed = urls;
        }
        for _ in 0..INSTALL_POLLS {
            let names = api.search_plugins().await.map_err(failed)?;
            if !names.is_empty() {
                return Ok(names);
            }
            tokio::time::sleep(POLL).await;
        }
        Ok(Vec::new())
    }

    async fn search(&self, query: Query) -> Result<Vec<Hit>, TaskError> {
        if query.mode != QueryMode::Search || query.kind != SearchKind::Torrent {
            return Err(failed("qBittorrent searches torrents only"));
        }
        let api = self.daemon.connect().await?.api;
        let plugins = query.site.as_deref().unwrap_or("all");
        let id = api.search_start(&query.text, plugins).await.map_err(failed)?;
        let hits = self.finished(&api, id).await;
        if let Err(error) = api.search_delete(id).await {
            tracing::warn!(%error, "couldn't delete qBittorrent search {id}");
        }
        hits
    }
}

#[cfg(test)]
mod tests;
