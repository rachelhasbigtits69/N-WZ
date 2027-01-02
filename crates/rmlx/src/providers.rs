//! Every built-in provider and pipeline step, each behind its own cargo feature; a real provider replaces a stub
//! inside its own crate, not here. `build`: fills `Providers`, joining plugin providers, switching off disabled or
//! tool-less ones; `Streams`, `Plugins`: web and plugin seams.

use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

use rmlx_engine::core::Media;
use rmlx_engine::registry::Registry;
#[cfg(any(feature = "archive", feature = "media"))]
use rmlx_engine::registry::lacking;
use rmlx_telegram::pool::Pool;
use rmlx_tools::Host;
use rmlx_types::{
    Account, Cloner, Compressor, DaemonUi, Downloader, Extractor, Remote, Resolver, Search, SeedrLinks, Step,
    StreamProbe, Streamer, Uploader,
};

pub struct Providers {
    pub resolvers: Registry<dyn Resolver>,
    pub downloaders: Registry<dyn Downloader>,
    pub uploaders: Registry<dyn Uploader>,
    pub cloners: Registry<dyn Cloner>,
    pub remotes: Registry<dyn Remote>,
    pub accounts: Registry<dyn Account>,
    pub seedr_links: Option<Arc<dyn SeedrLinks>>,
    pub search: Registry<dyn Search>,
    pub steps: Vec<Arc<dyn Step>>,
    pub media: Media,
    pub missing: BTreeMap<String, Vec<String>>,
    pub streams: Streams,
}

pub struct Streams {
    pub streamer: Option<Arc<dyn Streamer>>,
    pub probe: Option<Arc<dyn StreamProbe>>,
    pub daemons: Vec<Arc<dyn DaemonUi>>,
}

#[derive(Default)]
pub struct Plugins {
    pub host: Option<Arc<dyn rmlx_types::Plugins>>,
    pub commands: Vec<Arc<dyn rmlx_types::Command>>,
    pub providers: Added,
}

#[derive(Default)]
pub struct Added {
    pub resolvers: Vec<Arc<dyn Resolver>>,
    pub downloaders: Vec<Arc<dyn Downloader>>,
    pub uploaders: Vec<Arc<dyn Uploader>>,
    #[cfg_attr(not(feature = "archive"), allow(dead_code, reason = "no archive step to join"))]
    pub extractors: Vec<Arc<dyn Extractor>>,
    #[cfg_attr(not(feature = "archive"), allow(dead_code, reason = "no archive step to join"))]
    pub compressors: Vec<Arc<dyn Compressor>>,
    pub search: Vec<Arc<dyn Search>>,
}

#[allow(unused_mut, unused_variables, reason = "a build without some of the providers")]
pub fn build(host: &Host, telegram: Option<Arc<Pool>>, disabled: &HashSet<String>, added: Added) -> Providers {
    let Added {
        resolvers: more_resolvers,
        downloaders: more_downloaders,
        uploaders: more_uploaders,
        search: more_search,
        ..
    } = added;
    let mut resolvers = Registry::<dyn Resolver>::new(disabled.iter().cloned());
    let mut downloaders = Registry::<dyn Downloader>::new(disabled.iter().cloned());
    let mut uploaders = Registry::<dyn Uploader>::new(disabled.iter().cloned());
    let mut cloners = Registry::<dyn Cloner>::new(disabled.iter().cloned());
    let mut remotes = Registry::<dyn Remote>::new(disabled.iter().cloned());
    let mut accounts = Registry::<dyn Account>::new(disabled.iter().cloned());
    let mut search = Registry::<dyn Search>::new(disabled.iter().cloned());
    let mut steps: Vec<Arc<dyn Step>> = rmlx_engine::runtime::steps::all();
    let mut missing = BTreeMap::new();
    let mut daemons: Vec<Arc<dyn DaemonUi>> = Vec::new();
    let mut usable = |id: &str, lacks: Option<(String, Vec<String>)>| {
        let ok = lacks.is_none() && !disabled.contains(id);
        missing.extend(lacks);
        ok
    };

    #[cfg(feature = "http")]
    {
        downloaders.register(rmlx_provider_http::downloader(host));
        search.register(rmlx_provider_http::search(host));
    }
    #[cfg(feature = "torrent")]
    downloaders.register(if cfg!(feature = "test-mode") && std::env::var_os("RMLX_TEST_NO_DHT").is_some() {
        Arc::new(rmlx_provider_torrent::Torrent::isolated(host.data.join("torrent")))
    } else {
        rmlx_provider_torrent::downloader(host)
    });
    #[cfg(feature = "aria2")]
    downloaders.register(rmlx_provider_aria2::downloader(host));
    #[cfg(feature = "qbittorrent")]
    {
        let (downloader, ui, qbit_search) = rmlx_provider_qbittorrent::with_ui(host);
        downloaders.register(downloader);
        search.register(qbit_search);
        daemons.push(ui);
    }
    #[cfg(feature = "tg-transfer")]
    let streamer: Option<Arc<dyn Streamer>> = Some(rmlx_provider_tg_transfer::streamer(host, telegram.clone()));
    #[cfg(not(feature = "tg-transfer"))]
    let streamer: Option<Arc<dyn Streamer>> = None;
    #[cfg(feature = "tg-transfer")]
    {
        downloaders.register(rmlx_provider_tg_transfer::downloader(host, telegram.clone()));
        uploaders.register(rmlx_provider_tg_transfer::uploader(host, telegram.clone()));
    }
    #[cfg(feature = "ytdlp")]
    downloaders.register(rmlx_provider_ytdlp::downloader(host));
    #[cfg(feature = "gdrive")]
    {
        downloaders.register(rmlx_provider_gdrive::downloader(host));
        uploaders.register(rmlx_provider_gdrive::uploader(host));
        cloners.register(rmlx_provider_gdrive::cloner(host));
        remotes.register(rmlx_provider_gdrive::remote(host));
    }
    #[cfg(feature = "rclone")]
    {
        downloaders.register(rmlx_provider_rclone::downloader(host));
        uploaders.register(rmlx_provider_rclone::uploader(host));
        cloners.register(rmlx_provider_rclone::cloner(host));
        remotes.register(rmlx_provider_rclone::remote(host));
    }
    #[cfg(feature = "jdownloader")]
    downloaders.register(rmlx_provider_jdownloader::downloader(host));
    #[cfg(feature = "sabnzbd")]
    {
        let (downloader, ui) = rmlx_provider_sabnzbd::with_ui(host);
        downloaders.register(downloader);
        daemons.push(ui);
    }
    #[cfg(feature = "mega")]
    {
        downloaders.register(rmlx_provider_mega::downloader(host));
        uploaders.register(rmlx_provider_mega::uploader(host));
        cloners.register(rmlx_provider_mega::cloner(host));
        accounts.register(rmlx_provider_mega::account(host));
    }
    #[cfg(feature = "seedr")]
    {
        resolvers.register(rmlx_provider_seedr::resolver(host));
        accounts.register(rmlx_provider_seedr::account(host));
    }
    #[cfg(feature = "seedr")]
    let seedr_links: Option<Arc<dyn SeedrLinks>> = Some(rmlx_provider_seedr::links(host));
    #[cfg(not(feature = "seedr"))]
    let seedr_links: Option<Arc<dyn SeedrLinks>> = None;
    #[cfg(feature = "youtube")]
    uploaders.register(rmlx_provider_youtube::uploader(host));
    #[cfg(feature = "web")]
    uploaders.register(crate::save::uploader());
    #[cfg(feature = "tg-clone")]
    cloners.register(rmlx_provider_tg_clone::cloner(host, telegram));
    #[cfg(feature = "archive")]
    {
        use rmlx_provider_archive as archive;
        let mut extractors: Vec<_> =
            archive::extractors(host).into_iter().filter(|e| usable(e.id(), lacking(&**e, &host.tools))).collect();
        let mut compressors: Vec<_> =
            archive::compressors(host).into_iter().filter(|c| usable(c.id(), lacking(&**c, &host.tools))).collect();
        extractors.extend(added.extractors);
        compressors.extend(added.compressors);
        steps.extend(archive::steps(host, extractors, compressors));
    }
    #[cfg(feature = "media")]
    let (media, stream_probe) = {
        use rmlx_provider_media as provider;
        let prober = provider::prober(host);
        let thumbnailer = provider::thumbnailer(host, Arc::clone(&prober));
        let transcoder = provider::transcoder(host, Arc::clone(&prober));
        usable(prober.id(), lacking(&*prober, &host.tools));
        usable(thumbnailer.id(), lacking(&*thumbnailer, &host.tools));
        usable(transcoder.id(), lacking(&*transcoder, &host.tools));
        steps.extend(provider::steps(&prober, &thumbnailer, &transcoder));
        (Media { thumbnailer: Some(thumbnailer), prober: Some(prober) }, Some(provider::stream_probe(host)))
    };
    #[cfg(not(feature = "media"))]
    let (media, stream_probe) = (Media::default(), None);
    more_resolvers.into_iter().for_each(|r| resolvers.register(r));
    more_downloaders.into_iter().for_each(|d| downloaders.register(d));
    more_uploaders.into_iter().for_each(|u| uploaders.register(u));
    more_search.into_iter().for_each(|s| search.register(s));
    missing.extend(downloaders.disable_lacking(&host.tools));
    missing.extend(uploaders.disable_lacking(&host.tools));
    missing.extend(cloners.disable_lacking(&host.tools));
    missing.extend(remotes.disable_lacking(&host.tools));
    missing.extend(accounts.disable_lacking(&host.tools));
    missing.extend(search.disable_lacking(&host.tools));
    #[cfg(feature = "mega")]
    let mega = rmlx_provider_mega::BUILT;
    #[cfg(not(feature = "mega"))]
    let mega = false;
    if !mega {
        missing.insert("MEGA".into(), Vec::new());
    }
    Providers {
        resolvers,
        downloaders,
        uploaders,
        cloners,
        remotes,
        accounts,
        seedr_links,
        search,
        steps,
        media,
        missing,
        streams: Streams { streamer, probe: stream_probe, daemons },
    }
}

#[cfg(test)]
mod tests;
