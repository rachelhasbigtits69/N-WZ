//! A resolver plugin as a `Resolver`. `takes`: declines URLs outside the manifest's `domains` without asking, though
//! magnets, `.torrent` and `.nzb` always pass; `resolve`: asks the plugin, which may clean up after a cancel, and gives
//! back at once what it still finished; `release`: errors only reach the plugin's log.

use std::sync::Arc;

use async_trait::async_trait;
use rmlx_net::HostGlob;
use rmlx_plugin_api::host::resolver::ResolverPre;
use rmlx_plugin_api::host::types as wit;
use rmlx_types::{Accept, Provider, Resolution, Resolver, Source, TaskCtx, TaskError};

use super::convert::{accept, answer, resolution, source};
use super::{blocking, for_task, name};
use crate::host::{cancelled, refused};
use crate::runtime::{Call, Plugin};

#[derive(Debug)]
pub struct PluginResolver {
    plugin: Arc<Plugin>,
    domains: Vec<HostGlob>,
}

impl PluginResolver {
    #[must_use]
    pub fn new(plugin: Arc<Plugin>) -> Self {
        let domains = plugin.manifest().domains.iter().filter_map(|glob| glob.parse().ok()).collect();
        Self { plugin, domains }
    }

    fn takes(&self, source: &Source) -> bool {
        let Source::Url(url) = source else { return true };
        let url = reqwest::Url::parse(url.expose()).ok();
        url.as_ref().and_then(reqwest::Url::host_str).is_some_and(|host| self.domains.iter().any(|d| d.matches(host)))
    }
}

impl Provider for PluginResolver {
    fn id(&self) -> &str {
        name(&self.plugin)
    }
}

#[async_trait]
impl Resolver for PluginResolver {
    fn accepts(&self, link: &Source) -> Accept {
        let Some(asked) = source(link).filter(|_| self.takes(link)) else { return Accept::No };
        accept(blocking(|| async {
            let call = self.plugin.call(Call::default(), |mut store, pre| async move {
                let plugin = ResolverPre::new(pre)?.instantiate_async(&mut store).await?;
                plugin.call_accepts(&mut store, &asked).await
            });
            call.await.ok().flatten()
        }))
    }

    async fn resolve(&self, asked: &Source, ctx: &TaskCtx) -> Result<Resolution, TaskError> {
        let asked = source(asked).ok_or_else(|| refused("not a source a plugin takes"));
        let cancel = ctx.cancel.clone();
        let call = Arc::clone(&self.plugin).call_tidying(for_task(ctx), move |mut store, pre| async move {
            let asked = asked?;
            if cancel.is_cancelled() {
                return Ok(Err(cancelled()));
            }
            let plugin = ResolverPre::new(pre)?.instantiate_async(&mut store).await?;
            let resolved = plugin.call_resolve(&mut store, &asked).await?;
            if cancel.is_cancelled()
                && let Ok(wit::Resolution { release: Some(handle), .. }) = &resolved
            {
                plugin.call_release(&mut store, handle).await?;
            }
            Ok(resolved)
        });
        answer(call.await).map(resolution)
    }

    async fn release(&self, handle: &str) {
        let call = self.plugin.call(Call::default(), |mut store, pre| async move {
            let plugin = ResolverPre::new(pre)?.instantiate_async(&mut store).await?;
            plugin.call_release(&mut store, handle).await
        });
        drop(call.await);
    }
}
