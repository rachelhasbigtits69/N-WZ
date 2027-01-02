//! A search plugin as a `Search`. `PluginSearch`: asks the plugin its kinds once; `search` cuts its hits to the
//! query's limit and gives the plugin the largest number for 0, the bot's word for no limit.

use std::sync::Arc;

use async_trait::async_trait;
use rmlx_plugin_api::host::search::SearchPre;
use rmlx_plugin_api::host::types as wit;
use rmlx_types::{Hit, Provider, Query, Search, SearchKind, TaskError};

use super::convert::{answer, hit, search_kind, wit_search_kind};
use super::{blocking, name};
use crate::runtime::{Call, Plugin};

#[derive(Debug)]
pub struct PluginSearch {
    plugin: Arc<Plugin>,
    kinds: Vec<SearchKind>,
}

impl PluginSearch {
    #[must_use]
    pub fn new(plugin: Arc<Plugin>) -> Self {
        let kinds = blocking(|| async {
            let call = plugin.call(Call::default(), |mut store, pre| async move {
                let plugin = SearchPre::new(pre)?.instantiate_async(&mut store).await?;
                plugin.call_kinds(&mut store).await
            });
            call.await.unwrap_or_default()
        });
        let kinds = kinds.unwrap_or_default().into_iter().map(search_kind).collect();
        Self { plugin, kinds }
    }
}

impl Provider for PluginSearch {
    fn id(&self) -> &str {
        name(&self.plugin)
    }
}

#[async_trait]
impl Search for PluginSearch {
    fn kinds(&self) -> &[SearchKind] {
        &self.kinds
    }

    async fn search(&self, query: Query) -> Result<Vec<Hit>, TaskError> {
        let limit = if query.limit == 0 { u32::MAX } else { query.limit };
        let query = wit::Query { text: query.text, kind: wit_search_kind(query.kind), site: query.site, limit };
        let call = self.plugin.call(Call::default(), |mut store, pre| async move {
            let plugin = SearchPre::new(pre)?.instantiate_async(&mut store).await?;
            plugin.call_search(&mut store, &query).await
        });
        let hits = answer(call.await)?.into_iter().take(limit as usize);
        Ok(hits.map(hit).collect())
    }
}
