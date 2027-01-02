//! The plugin host behind the `plugins` feature. `start`: loads enabled plugins, with installs fetched from public
//! addresses only; `add`: registers each as its provider kind; `reserved`: command names and button areas no plugin
//! may take; `DEFAULTS`: plugins a bot gets at its first start, tried again at the next one when that fails.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use rmlx_frontend_telegram::dispatch::handler::{AREAS, COMMANDS};
use rmlx_net::{Client, Url};
use rmlx_plugin_api::manifest::PluginKind;
use rmlx_plugin_host::{
    GITHUB_API, Lifecycle, Limits, OFFICIAL, Plugin, PluginCommand, PluginCompressor, PluginDownloader,
    PluginExtractor, PluginResolver, PluginSearch, PluginUploader, Runtime, Source, Sources,
};
use rmlx_store::Store;
use rmlx_tools::Host;
use rmlx_types::{Command, Complete, OptionValue, Secret};

use tracing::{info, warn};

use crate::providers::Plugins;

pub const DEFAULTS: &[&str] = &["direct_links"];
const DEFAULT_WAIT: Duration = Duration::from_secs(60);

fn add(plugins: &mut Plugins, plugin: Plugin) {
    let plugin = Arc::new(plugin);
    let providers = &mut plugins.providers;
    match plugin.manifest().kind {
        PluginKind::Command => {
            let commands = PluginCommand::all(&plugin).into_iter().map(|c| Arc::new(c) as Arc<dyn Command>);
            plugins.commands.extend(commands);
        }
        PluginKind::Resolver => providers.resolvers.push(Arc::new(PluginResolver::new(plugin))),
        PluginKind::Uploader => providers.uploaders.push(Arc::new(PluginUploader::new(plugin))),
        PluginKind::Downloader => providers.downloaders.push(Arc::new(PluginDownloader::new(plugin))),
        PluginKind::Extractor => providers.extractors.push(Arc::new(PluginExtractor::new(plugin))),
        PluginKind::Compressor => providers.compressors.push(Arc::new(PluginCompressor::new(plugin))),
        PluginKind::Search => providers.search.push(Arc::new(PluginSearch::new(plugin))),
    }
}

fn reserved() -> Vec<String> {
    let commands = COMMANDS.iter().flat_map(|c| c.names.iter());
    commands.chain(AREAS.iter().map(|a| &a.name)).map(|name| (*name).to_owned()).collect()
}

pub async fn start(
    host: &Host,
    store: Arc<dyn Store>,
    client: Client,
    complete: Option<Arc<dyn Complete>>,
    defaults: &[&str],
) -> anyhow::Result<Plugins> {
    let settings = &*host.settings;
    if settings.get("DISABLE_PLUGINS") == Some(OptionValue::Bool(true)) {
        info!("DISABLE_PLUGINS is set: no plugin loads");
        return Ok(Plugins::default());
    }
    let token = match settings.get("PLUGIN_GITHUB_TOKEN") {
        Some(OptionValue::Str(token)) if !token.is_empty() => Some(Secret::new(token)),
        _ => None,
    };
    let indexes = match settings.get("PLUGIN_INDEXES") {
        Some(OptionValue::List(urls)) => {
            urls.into_iter().filter_map(|url| if let OptionValue::Str(url) = url { Some(url) } else { None }).collect()
        }
        _ => Vec::new(),
    };
    let runtime = Runtime::new(store.clone(), Arc::clone(&host.tools));
    let runtime = match complete {
        Some(complete) => runtime.with_complete(complete),
        None => runtime,
    };
    let lifecycle = Arc::new(Lifecycle {
        root: host.data.join("plugins"),
        store,
        runtime: Arc::new(runtime),
        sources: Sources::new(client, Url::parse(GITHUB_API)?, token, indexes),
        tools: Arc::clone(&host.tools),
        reserved: reserved(),
        bot: env!("CARGO_PKG_VERSION").parse()?,
        failed: Mutex::default(),
    });
    let official = Source::Github { repo: OFFICIAL.into(), tag: None };
    for name in defaults {
        match tokio::time::timeout(DEFAULT_WAIT, lifecycle.add_default(&official, name)).await {
            Ok(Ok(true)) => info!(plugin = name, "added the default plugin"),
            Ok(Ok(false)) => {}
            Ok(Err(error)) => {
                warn!(plugin = name, %error, "the default plugin wasn't added; the next start tries again")
            }
            Err(_) => warn!(plugin = name, "adding the default plugin took too long; the next start tries again"),
        }
    }
    let booted = lifecycle.boot(Limits::default()).await;
    info!(loaded = booted.loaded.len(), failed = booted.failed.len(), "plugins started");
    let mut plugins = Plugins { host: Some(lifecycle), ..Plugins::default() };
    booted.loaded.into_iter().for_each(|plugin| add(&mut plugins, plugin));
    Ok(plugins)
}

#[cfg(test)]
mod tests;
