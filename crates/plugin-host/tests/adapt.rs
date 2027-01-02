//! Tests that each plugin adapter passes its testkit suite on its fixture through the real host.

#![cfg(test)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use async_trait::async_trait;
use rmlx_plugin_api::manifest::Manifest;
use rmlx_plugin_host::{
    Grants, Limits, Plugin, PluginCommand, PluginCompressor, PluginDownloader, PluginExtractor, PluginResolver,
    PluginSearch, PluginUploader, Runtime,
};
use rmlx_store::{Collection, Mode, Store, StoreError};
use rmlx_testkit::Env;
use rmlx_tools::Registry;
use rmlx_types::{
    Accept, Actor, ArchiveFormat, CompressJob, Destination, DownloadJob, FileSet, Invocation, Query, QueryMode,
    Resolver, SearchKind, Secret, Source, Surface, TaskError, UserId,
};
use serde_json::Value;

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures");

#[derive(Debug)]
struct NoStore;

#[async_trait]
impl Store for NoStore {
    async fn get(&self, _: Collection, _: &str) -> Result<Option<Value>, StoreError> {
        Ok(None)
    }
    async fn list(&self, _: Collection) -> Result<Vec<(String, Value)>, StoreError> {
        Ok(Vec::new())
    }
    async fn put(&self, _: Collection, _: &str, _: &Value) -> Result<(), StoreError> {
        Ok(())
    }
    async fn delete(&self, _: Collection, _: &str) -> Result<(), StoreError> {
        Ok(())
    }
    async fn put_file(&self, _: &str, _: &[u8]) -> Result<PathBuf, StoreError> {
        Err(StoreError::Closed)
    }
    async fn file(&self, _: &str) -> Result<Option<PathBuf>, StoreError> {
        Ok(None)
    }
    async fn delete_file(&self, _: &str) -> Result<(), StoreError> {
        Ok(())
    }
    fn mode(&self) -> Mode {
        Mode::Sqlite
    }
    async fn close(&self) {}
}

fn manifest(fixture: &str) -> String {
    std::fs::read_to_string(Path::new(FIXTURES).join(fixture).join("plugin.toml")).unwrap()
}

fn load(fixture: &str, manifest: &str) -> Arc<Plugin> {
    let folder = tempfile::tempdir().unwrap();
    let wasm = rmlx_plugin_template::build(&Path::new(FIXTURES).join("Cargo.toml"), fixture).unwrap();
    std::fs::copy(wasm, folder.path().join("plugin.wasm")).unwrap();
    let manifest = Manifest::parse(manifest).unwrap();
    let grants = Grants::new(&manifest, &manifest.permissions).unwrap();
    let runtime = Runtime::new(Arc::new(NoStore), Arc::new(Registry::default()));
    Arc::new(runtime.load(folder.path(), manifest, grants, Limits::default()).unwrap())
}

fn shout() -> PluginCommand {
    let plugin = load("echo", &format!("{}\n[[commands]]\nname = \"shout\"\n", manifest("echo")));
    PluginCommand::all(&plugin).into_iter().find(|c| rmlx_types::Provider::id(c) == "shout").unwrap()
}

rmlx_testkit::command_contract!(|_| shout(), |_| Invocation {
    actor: Actor { user: UserId(1), surface: Surface::Telegram },
    args: "hi".into(),
    attachment: None,
});

rmlx_testkit::resolver_contract!(|_| PluginResolver::new(load("resolver", &manifest("resolver"))), |_| Source::Url(
    Secret::new("https://files.example.com/a.bin")
));

#[tokio::test]
async fn a_resolver_declines_other_domains_and_a_trap_fails_only_its_task() {
    let env = Env::start().await.unwrap();
    let resolver = PluginResolver::new(load("resolver", &manifest("resolver")));
    let url = |link: &str| Source::Url(Secret::new(link));
    assert_eq!(resolver.accepts(&url("https://example.org/a.bin")), Accept::No);
    let trap = resolver.resolve(&url("https://trap.example.com/a.bin"), &env.ctx()).await;
    assert!(matches!(trap, Err(TaskError::Failed { .. })), "{trap:?}");
    resolver.resolve(&url("https://files.example.com/a.bin"), &env.ctx()).await.unwrap();
}

rmlx_testkit::uploader_contract!(|_| PluginUploader::new(load("uploader", &manifest("uploader"))), |env| {
    let files = FileSet::from(vec![env.file("a.bin", 5000).unwrap(), env.file("b.bin", 3000).unwrap()]);
    (files, Destination::Ext { provider: "uploader".into(), params: BTreeMap::new() })
});

rmlx_testkit::search_contract!(|_| PluginSearch::new(load("search", &manifest("search"))), |_| Query {
    text: "ubuntu".into(),
    kind: SearchKind::Torrent,
    site: None,
    limit: 5,
    mode: QueryMode::Search,
});

#[tokio::test(flavor = "multi_thread")]
async fn a_search_without_a_limit_keeps_every_hit_and_its_magnet() {
    let search = PluginSearch::new(load("search", &manifest("search")));
    for (limit, hits) in [(0, 3), (2, 2)] {
        let query =
            Query { text: "ubuntu".into(), kind: SearchKind::Torrent, site: None, limit, mode: QueryMode::Search };
        let found = rmlx_types::Search::search(&search, query).await.unwrap();
        assert_eq!(found.len(), hits, "limit {limit}");
        assert!(found.iter().all(|hit| hit.magnet.as_ref() == Some(&hit.link)), "{found:?}");
    }
}

rmlx_testkit::extractor_contract!(|_| PluginExtractor::new(load("archive", &manifest("archive"))), |env| env
    .file("a.zip", 4096)
    .unwrap());

rmlx_testkit::compressor_contract!(
    |_| PluginCompressor::new(load("archive", &manifest("archive").replace("extractor", "compressor"))),
    |env| CompressJob {
        files: FileSet::from(vec![env.file("a.bin", 4096).unwrap()]),
        source: "a.bin".into(),
        output: "a.bin.zip".into(),
        format: ArchiveFormat::Zip,
        password: None,
        volume_size: None,
    }
);

rmlx_testkit::downloader_contract!(|_| PluginDownloader::new(load("downloader", &manifest("downloader"))), |_| {
    Source::Magnet("magnet:?xt=urn:btih:abc".into())
});

#[tokio::test(flavor = "multi_thread")]
async fn a_download_without_files_fails() {
    let env = Env::start().await.unwrap();
    let downloader = PluginDownloader::new(load("downloader", &manifest("downloader")));
    let job = DownloadJob::owner(Source::Magnet("magnet:empty".into()));
    let made = rmlx_types::Downloader::download(&downloader, &job, &env.ctx()).await;
    assert!(matches!(&made, Err(TaskError::Failed { key, .. }) if key == "pipeline.resolve_empty"), "{made:?}");
}
