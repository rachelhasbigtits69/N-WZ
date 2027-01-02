//! Tests install, refusal, boot, update, restore and uninstall against a local server.

#![cfg(test)]

use std::collections::HashMap;
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use rmlx_net::{Client, Url};
use rmlx_plugin_host::{Error, Lifecycle, Limits, Runtime, Source, Sources};
use rmlx_store::{Plugin as Record, PluginKv, Sqlite, Store};
use rmlx_tools::Registry;
use rmlx_types::{InstallFrom, PluginState, Plugins, Role, Secret};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures");

fn echo_wasm() -> Vec<u8> {
    let fixtures = Path::new(FIXTURES);
    std::fs::read(rmlx_plugin_template::build(&fixtures.join("Cargo.toml"), "echo").unwrap()).unwrap()
}

fn manifest(version: &str, api: &str, permissions: &str, command: &str) -> String {
    format!(
        "name = \"echo\"\nversion = \"{version}\"\nkind = \"command\"\napi = \"{api}\"\n\
         permissions = [{permissions}]\n\n[[commands]]\nname = \"{command}\"\n\n\
         [config_schema.limit]\ntype = \"integer\"\nmin = 1\nmax = 10\n\n\
         [config_schema.api_key]\ntype = \"string\"\nsecret = true\n"
    )
}

fn zip_of(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, body) in files {
        zip.start_file(*name, SimpleFileOptions::default()).unwrap();
        zip.write_all(body).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn sha256(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(bytes))
}

type Routes = HashMap<String, (u16, Vec<u8>)>;
type Seen = Vec<(String, Option<String>)>;

#[derive(Clone)]
struct Server {
    url: String,
    routes: Arc<Mutex<Routes>>,
    seen: Arc<Mutex<Seen>>,
}

impl Server {
    async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let server = Self { url, routes: Arc::default(), seen: Arc::default() };
        let serving = server.clone();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(serving.clone().answer(stream));
            }
        });
        server
    }

    fn route(&self, path: &str, body: impl Into<Vec<u8>>) {
        self.routes.lock().unwrap().insert(path.into(), (200, body.into()));
    }

    fn redirect(&self, path: &str, to: String) {
        self.routes.lock().unwrap().insert(path.into(), (302, to.into_bytes()));
    }

    fn seen(&self) -> Seen {
        self.seen.lock().unwrap().clone()
    }

    async fn answer(self, stream: TcpStream) {
        let mut stream = BufReader::new(stream);
        let mut line = String::new();
        stream.read_line(&mut line).await.unwrap();
        let path = line.split_whitespace().nth(1).unwrap_or_default().to_owned();
        let mut auth = None;
        loop {
            line.clear();
            stream.read_line(&mut line).await.unwrap();
            if line.trim().is_empty() {
                break;
            }
            if let Some((name, value)) = line.split_once(':')
                && name.eq_ignore_ascii_case("authorization")
            {
                auth = Some(value.trim().to_owned());
            }
        }
        self.seen.lock().unwrap().push((path.clone(), auth));
        let (status, body) = self.routes.lock().unwrap().get(&path).cloned().unwrap_or((404, Vec::new()));
        let (location, body) = match status {
            302 => (format!("Location: {}\r\n", String::from_utf8_lossy(&body)), Vec::new()),
            _ => (String::new(), body),
        };
        let head =
            format!("HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n{location}\r\n", body.len());
        let stream = stream.get_mut();
        stream.write_all(head.as_bytes()).await.unwrap();
        stream.write_all(&body).await.unwrap();
    }
}

struct Env {
    _dir: tempfile::TempDir,
    root: PathBuf,
    store: Arc<dyn Store>,
    life: Lifecycle,
}

async fn env(api: &str) -> Env {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("plugins");
    let store: Arc<dyn Store> = Arc::new(Sqlite::open(dir.path().join("rmlx.db")).await.unwrap());
    let client = Client::guarded(Role::Owner, false).unwrap();
    let life = Lifecycle {
        root: root.clone(),
        store: Arc::clone(&store),
        runtime: Arc::new(Runtime::new(Arc::clone(&store), Arc::new(Registry::default()))),
        sources: Sources::new(client, Url::parse(api).unwrap(), Some(Secret::new("tok")), Vec::new()),
        tools: Arc::new(Registry::default()),
        reserved: vec!["mirror".into(), "m".into()],
        bot: semver::Version::new(1, 0, 0),
        failed: Mutex::default(),
    };
    Env { _dir: dir, root, store, life }
}

impl Env {
    async fn assert_clean(&self) {
        assert!(!self.root.join("echo").exists());
        let staging = self.root.join(".staging");
        assert!(!staging.exists() || std::fs::read_dir(staging).unwrap().next().is_none());
        assert!(self.store.load::<Record>("echo").await.unwrap().is_none());
    }

    async fn record(&self) -> Record {
        self.store.load::<Record>("echo").await.unwrap().unwrap()
    }
}

#[tokio::test]
async fn a_tagged_release_installs_with_the_token_kept_to_the_api() {
    let (api, cdn) = (Server::start().await, Server::start().await);
    let env = env(&api.url).await;
    let (toml, wasm) = (manifest("0.1.0", "0.3", "", "echo"), echo_wasm());
    for (tag, sums) in [
        ("v0", format!("{}  echo.plugin.toml\n{}  echo.wasm\n", sha256(toml.as_bytes()), "0".repeat(64))),
        ("v1", format!("{}  echo.plugin.toml\n{} *echo.wasm\n", sha256(toml.as_bytes()), sha256(&wasm))),
    ] {
        let assets: Vec<String> = ["echo.plugin.toml", "echo.wasm", "SHA256SUMS"]
            .iter()
            .map(|name| format!(r#"{{"name":"{name}","url":"{}/assets/{tag}/{name}"}}"#, api.url))
            .collect();
        let release = format!(r#"{{"tag_name":"{tag}","assets":[{}]}}"#, assets.join(","));
        api.route(&format!("/repos/o/echo/releases/tags/{tag}"), release);
        for (name, body) in
            [("echo.plugin.toml", toml.as_bytes()), ("echo.wasm", &wasm), ("SHA256SUMS", sums.as_bytes())]
        {
            api.redirect(&format!("/assets/{tag}/{name}"), format!("{}/{tag}/{name}", cdn.url));
            cdn.route(&format!("/{tag}/{name}"), body);
        }
    }

    let refused = env.life.install(&Source::parse("o/echo@v0").unwrap(), None).await.unwrap_err();
    assert!(refused.to_string().contains("checksum mismatch"), "{refused}");
    env.assert_clean().await;

    let card = env.life.install(&Source::parse("https://github.com/o/echo@v1").unwrap(), None).await.unwrap();
    assert_eq!((card.name.as_str(), card.version.as_str()), ("echo", "0.1.0"));
    assert!(env.root.join("echo/plugin.wasm").is_file() && env.root.join("echo/cache.cwasm").is_file());
    let record = env.record().await;
    assert_eq!((record.source.as_str(), record.enabled, record.sha256), ("o/echo@v1", false, sha256(&wasm)));
    assert!(api.seen().iter().all(|(_, auth)| auth.as_deref() == Some("Bearer tok")), "{:?}", api.seen());
    assert!(cdn.seen().iter().all(|(_, auth)| auth.is_none()), "{:?}", cdn.seen());
    assert!(cdn.seen().iter().any(|(path, _)| path == "/v1/echo.wasm"));

    api.route(
        "/repos/SilentDemonSD/rmlx-plugins/contents/index.json",
        r#"{"plugins":[{"id":"echo","version":"0.1.0","repo":"o/echo@v1"},{"id":"bare","version":"1"}]}"#,
    );
    cdn.route("/schema.json", r#"{"$schema":"x","properties":{}}"#);
    let sources = Sources::new(
        Client::guarded(Role::Owner, false).unwrap(),
        Url::parse(&api.url).unwrap(),
        None,
        vec![format!("{}/schema.json", cdn.url)],
    );
    let market = sources.market(false).await;
    assert_eq!(market.entries.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["echo"]);
    assert_eq!(market.entries[0].source().unwrap(), Source::parse("o/echo@v1").unwrap());
    assert!(market.problems[0].1.contains("SCHEMA"), "{:?}", market.problems);
}

#[tokio::test]
async fn a_refused_install_leaves_nothing() {
    let env = env("http://127.0.0.1:9/").await;
    let wasm = echo_wasm();
    for (toml, rule) in [
        (manifest("0.1.0", "0.4", "", "echo"), "api: 0.4 is not supported"),
        (manifest("0.1.0", "0.3", "", "mirror"), "/mirror is already used by the bot"),
    ] {
        let archive = zip_of(&[("echo/plugin.toml", toml.as_bytes()), ("echo/echo.wasm", &wasm)]);
        let refused = env.life.install(&Source::Upload(archive), None).await.unwrap_err();
        assert!(refused.to_string().contains(rule), "{refused}");
        env.assert_clean().await;
    }
    let two = zip_of(&[
        ("a/plugin.toml", manifest("0.1.0", "0.3", "", "echo").as_bytes()),
        ("b/plugin.toml", manifest("0.1.0", "0.3", "", "echo").replace("echo", "other").as_bytes()),
    ]);
    let choose = env.life.install(&Source::Upload(two), None).await.unwrap_err();
    assert!(matches!(&choose, Error::Choose(names) if names == &["echo", "other"]), "{choose}");
}

#[tokio::test]
async fn install_boot_update_restore_and_uninstall() {
    let server = Server::start().await;
    let env = env(&server.url).await;
    let wasm = echo_wasm();
    let serve = |toml: String, wasm: &[u8]| {
        server.route("/echo.zip", zip_of(&[("plugin.toml", toml.as_bytes()), ("plugin.wasm", wasm)]));
    };
    serve(manifest("0.1.0", "0.3", "", "echo"), &wasm);
    let plugins: &dyn Plugins = &env.life;
    let card = plugins.install(InstallFrom::Url(format!("{}/echo.zip", server.url)), None).await.unwrap();
    assert!(card.asks.is_empty());
    plugins.enable("echo").await.unwrap();

    let refused = plugins.set_setting("echo", "limit", Some("11".into())).await.unwrap_err();
    assert_eq!(refused.to_string(), "must be at most 10");
    plugins.set_setting("echo", "limit", Some("7".into())).await.unwrap();
    plugins.set_setting("echo", "api_key", Some("abcdefghijkl1234".into())).await.unwrap();
    let shown: Vec<_> = plugins.settings("echo").await.unwrap().into_iter().map(|s| (s.key, s.value)).collect();
    assert_eq!(shown, [("api_key".into(), Some("***1234".into())), ("limit".into(), Some("7".into()))]);
    plugins.set_setting("echo", "limit", None).await.unwrap();
    assert_eq!(plugins.settings("echo").await.unwrap()[1].value, None);

    let booted = env.life.boot(Limits::default()).await;
    assert_eq!((booted.loaded.len(), booted.failed.len()), (1, 0), "{:?}", booted.failed);
    assert_eq!(booted.loaded[0].manifest().name, "echo");

    let saved = env.root.join("echo/data/saved.txt");
    std::fs::create_dir_all(saved.parent().unwrap()).unwrap();
    std::fs::write(&saved, "kept").unwrap();
    let keeps = |step: &str| assert_eq!(std::fs::read_to_string(&saved).unwrap(), "kept", "{step}");

    serve(manifest("0.2.0", "0.3", "\"net:new.example\"", "echo"), &wasm);
    let card = env.life.update("echo").await.unwrap();
    keeps("update");
    assert!(!card.asks[0].granted && card.asks[0].words == "reach new.example");
    let record = env.record().await;
    assert_eq!((record.version.as_str(), record.enabled), ("0.2.0", false));
    assert_eq!(plugins.list().await[0].state, PluginState::Unapproved);
    assert!(plugins.enable("echo").await.unwrap_err().to_string().contains("approve"));

    serve(manifest("0.3.0", "0.3", "", "echo"), b"not a component");
    assert!(env.life.update("echo").await.unwrap_err().to_string().contains("doesn't compile"));
    assert_eq!(std::fs::read(env.root.join("echo/plugin.wasm")).unwrap(), wasm);
    assert!(std::fs::read_to_string(env.root.join("echo/plugin.toml")).unwrap().contains("0.2.0"));
    assert_eq!(env.record().await.version, "0.2.0");

    plugins.approve("echo").await.unwrap();
    plugins.enable("echo").await.unwrap();
    serve(manifest("0.2.0", "0.3", "\"net:new.example\"", "echo"), &wasm);
    std::fs::remove_file(env.root.join("echo/plugin.wasm")).unwrap();
    let booted = env.life.boot(Limits::default()).await;
    assert_eq!(booted.loaded.len(), 1, "{:?}", booted.failed);
    assert!(env.root.join("echo/plugin.wasm").is_file());
    keeps("restore");
    let (folder, stage) = (env.root.join("echo"), env.root.join(".staging/cut"));
    for renames in 1..=3 {
        std::fs::create_dir_all(stage.join("plugin")).unwrap();
        std::fs::write(stage.join("plugin/plugin.wasm"), "newer").unwrap();
        std::fs::copy(folder.join("plugin.toml"), stage.join("plugin/plugin.toml")).unwrap();
        let steps = [
            ("echo", ".staging/cut/old"),
            (".staging/cut/old/data", ".staging/cut/plugin/data"),
            (".staging/cut/plugin", "echo"),
        ];
        for (from, to) in &steps[..renames] {
            std::fs::rename(env.root.join(from), env.root.join(to)).unwrap();
        }
        let booted = env.life.boot(Limits::default()).await;
        assert_eq!(booted.loaded.len(), 1, "{:?}", booted.failed);
        assert_eq!(std::fs::read(folder.join("plugin.wasm")).unwrap(), wasm);
        keeps("an update cut off by a crash");
        assert!(!stage.exists());
    }
    std::fs::remove_dir_all(env.root.join("echo")).unwrap();
    assert_eq!(env.life.boot(Limits::default()).await.loaded.len(), 1);

    for plugin in ["echo", "echox"] {
        env.store.save(&PluginKv { plugin: plugin.into(), key: "k".into(), value: "1".into() }).await.unwrap();
    }
    plugins.uninstall("echo").await.unwrap();
    env.assert_clean().await;
    let kv: Vec<String> = env.store.load_all::<PluginKv>().await.unwrap().into_iter().map(|kv| kv.plugin).collect();
    assert_eq!(kv, ["echox"]);
}

#[tokio::test]
async fn a_default_plugin_comes_once_and_only_harmless_ones_are_approved_unasked() {
    let server = Server::start().await;
    let source = Source::Url { url: format!("{}/echo.zip", server.url), sha256: None };
    let wasm = echo_wasm();
    for (permissions, state) in [
        ("\"net:*.example.com\", \"fs:plugin-data\"", PluginState::Enabled),
        ("\"net:*\"", PluginState::Unapproved),
        ("\"net:example.com\", \"run:ffmpeg\"", PluginState::Unapproved),
    ] {
        let env = env(&server.url).await;
        let toml = manifest("0.1.0", "0.3", permissions, "echo");
        server.route("/echo.zip", "broken");
        env.life.add_default(&source, "echo").await.unwrap_err();
        server.route("/echo.zip", zip_of(&[("plugin.toml", toml.as_bytes()), ("plugin.wasm", &wasm)]));
        assert!(env.life.add_default(&source, "echo").await.unwrap(), "tried again after a failure");
        assert_eq!(env.life.list().await[0].state, state, "{permissions}");
        assert!(!env.life.add_default(&source, "echo").await.unwrap());
        env.life.uninstall("echo").await.unwrap();
        assert!(!env.life.add_default(&source, "echo").await.unwrap(), "a removed one stays away");
        env.assert_clean().await;
    }
}
