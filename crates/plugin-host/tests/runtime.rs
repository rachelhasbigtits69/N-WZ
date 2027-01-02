//! Tests loading from cache, running an older-ABI plugin and refusing an undeclared host.

#![cfg(test)]

use std::path::Path;
use std::sync::Arc;

use rmlx_plugin_api::host::command::CommandPre;
use rmlx_plugin_api::host::types::{Error, ErrorKind, Invocation, Reply};
use rmlx_plugin_api::manifest::Manifest;
use rmlx_plugin_host::{Call, Grants, Limits, Plugin, Runtime};
use rmlx_store::{Sqlite, Store};
use rmlx_tools::Registry;

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures");

async fn runtime(folder: &Path) -> Runtime {
    let store: Arc<dyn Store> = Arc::new(Sqlite::open(folder.join("rmlx.db")).await.unwrap());
    Runtime::new(store, Arc::new(Registry::default()))
}

fn probe(runtime: &Runtime, folder: &Path) -> Plugin {
    let fixtures = Path::new(FIXTURES);
    let wasm = rmlx_plugin_template::build(&fixtures.join("Cargo.toml"), "probe").unwrap();
    std::fs::copy(wasm, folder.join("plugin.wasm")).unwrap();
    let manifest = Manifest::parse(&std::fs::read_to_string(fixtures.join("probe/plugin.toml")).unwrap()).unwrap();
    let grants = Grants::new(&manifest, &manifest.permissions).unwrap();
    runtime.load(folder, manifest, grants, Limits::default()).unwrap()
}

async fn invoke(plugin: &Plugin, args: &str) -> Result<Reply, Error> {
    let invocation = Invocation { command: "probe".into(), args: args.into(), user: 1, attachment: None };
    let call = plugin.call(Call::default(), |mut store, pre| async move {
        let probe = CommandPre::new(pre)?.instantiate_async(&mut store).await?;
        probe.call_invoke(&mut store, &invocation).await
    });
    call.await.and_then(|reply| reply)
}

#[tokio::test]
async fn a_plugin_runs_through_the_host_and_loads_again_from_its_cache() {
    let folder = tempfile::tempdir().unwrap();
    let runtime = runtime(folder.path()).await;
    let plugin = probe(&runtime, folder.path());
    assert_eq!(invoke(&plugin, "echo hi").await.unwrap().text, "hi");
    assert!(folder.path().join("cache.cwasm").is_file());
    let again = probe(&runtime, folder.path());
    assert_eq!(invoke(&again, "echo again").await.unwrap().text, "again");
}

#[tokio::test]
async fn a_plugin_built_against_0_3_0_still_runs() {
    let (folder, fixtures) = (tempfile::tempdir().unwrap(), Path::new(FIXTURES));
    std::fs::copy(fixtures.join("echo-0.3.0.wasm"), folder.path().join("plugin.wasm")).unwrap();
    let manifest = Manifest::parse(&std::fs::read_to_string(fixtures.join("echo/plugin.toml")).unwrap()).unwrap();
    let runtime = runtime(folder.path()).await;
    let plugin = runtime.load(folder.path(), manifest, Grants::default(), Limits::default()).unwrap();
    assert_eq!(invoke(&plugin, "hi").await.unwrap().text, "<b>echo</b>: hi");
}

#[tokio::test]
async fn a_plugin_calling_an_undeclared_host_is_refused() {
    let folder = tempfile::tempdir().unwrap();
    let plugin = probe(&runtime(folder.path()).await, folder.path());
    let error = invoke(&plugin, "http https://undeclared.test/").await.unwrap_err();
    assert_eq!((error.kind, error.key.as_str()), (ErrorKind::Refused, "plugin_refused"), "{}", error.detail);
}
