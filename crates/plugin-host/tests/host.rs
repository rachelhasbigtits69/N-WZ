//! Tests the host's permission checks, limits, cancellation and import rules against fixture plugins.

#![cfg(test)]

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use rmlx_plugin_api::host::command::CommandPre;
use rmlx_plugin_api::host::types::{Error, ErrorKind, Invocation, TaskFile, UploadJob};
use rmlx_plugin_api::host::uploader::UploaderPre;
use rmlx_plugin_api::manifest::{Manifest, Permission};
use rmlx_plugin_host::{Call, Grants, Limits, Plugin, PluginCommand, PluginResolver, Runtime};
use rmlx_store::{PluginKv, Sqlite, Store};
use rmlx_testkit::{Env, FakeComplete};
use rmlx_tools::Registry;
use rmlx_types::{
    Actor, AiError, Answer, AskError, Asker, Command, Complete, Prompt, Resolver, Secret, Source, Surface, TaskCtx,
    TaskError, TaskId, UserId,
};
use tokio::sync::Notify;

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures");

struct Host {
    dir: tempfile::TempDir,
    store: Arc<dyn Store>,
    runtime: Runtime,
}

impl Host {
    async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let store: Arc<dyn Store> = Arc::new(Sqlite::open(dir.path().join("rmlx.db")).await.unwrap());
        Self { runtime: Runtime::new(Arc::clone(&store), Arc::new(Registry::default())), store, dir }
    }

    async fn with_ai(complete: Arc<dyn Complete>) -> Self {
        let Self { dir, store, runtime } = Self::new().await;
        Self { runtime: runtime.with_complete(complete), store, dir }
    }

    fn load(&self, name: &str, approved: &[&str], limits: Limits) -> Plugin {
        let manifest = std::fs::read_to_string(Path::new(FIXTURES).join(name).join("plugin.toml")).unwrap();
        self.load_as(name, name, Manifest::parse(&manifest).unwrap(), approved, limits)
    }

    fn load_as(&self, name: &str, fixture: &str, manifest: Manifest, approved: &[&str], limits: Limits) -> Plugin {
        let fixtures = Path::new(FIXTURES);
        let folder = self.dir.path().join("plugins").join(name);
        std::fs::create_dir_all(&folder).unwrap();
        let wasm = rmlx_plugin_template::build(&fixtures.join("Cargo.toml"), fixture).unwrap();
        std::fs::copy(wasm, folder.join("plugin.wasm")).unwrap();
        let approved: Vec<_> = approved.iter().map(|p| p.parse().unwrap()).collect();
        let grants = Grants::new(&manifest, &approved).unwrap();
        self.runtime.load(&folder, manifest, grants, limits).unwrap()
    }
}

async fn invoke(plugin: &Plugin, command: &str, args: &str) -> Result<String, Error> {
    let invocation = Invocation { command: command.into(), args: args.into(), user: 1, attachment: None };
    let call = plugin.call(Call::default(), |mut store, pre| async move {
        let plugin = CommandPre::new(pre)?.instantiate_async(&mut store).await?;
        plugin.call_invoke(&mut store, &invocation).await
    });
    call.await.and_then(|reply| reply).map(|reply| reply.text)
}

async fn upload(plugin: &Plugin, ctx: &TaskCtx, files: &[(&str, u64)], script: &str) -> Result<String, Error> {
    let files = files.iter().map(|(path, size)| TaskFile { file: u32::MAX, path: (*path).into(), size: *size });
    let job = UploadJob { files: files.collect(), name: "job".into(), destination: Some(script.into()) };
    let call = Call { task: Some(ctx.clone()), ..Call::default() };
    let call = plugin.call(call, |mut store, pre| async move {
        let plugin = UploaderPre::new(pre)?.instantiate_async(&mut store).await?;
        plugin.call_upload(&mut store, &job).await
    });
    call.await.and_then(|uploaded| uploaded).map(|uploaded| uploaded.path.unwrap_or_default())
}

fn refused(result: Result<String, Error>) {
    let error = result.unwrap_err();
    assert_eq!((error.kind, error.key.as_str()), (ErrorKind::Refused, "plugin_refused"), "{}", error.detail);
}

fn link(target: &Path, link: &Path) -> bool {
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, link).unwrap();
        true
    }
    #[cfg(windows)]
    {
        if target.is_dir() {
            let mut made = std::process::Command::new("cmd");
            made.args(["/C", "mklink", "/J"]).arg(link).arg(target);
            return made.output().unwrap().status.success();
        }
        std::os::windows::fs::symlink_file(target, link).is_ok()
    }
}

#[tokio::test]
async fn files_stay_inside_their_folders() {
    let (host, env) = (Host::new().await, Env::start().await.unwrap());
    let plugin = host.load("files", &["fs:task", "fs:plugin-data"], Limits::default());
    let ctx = env.ctx();
    let task = env.folder();
    let data = task.parent().unwrap();
    std::fs::write(task.join("a.txt"), "task file").unwrap();
    std::fs::write(data.join("config.toml"), "BOT_TOKEN").unwrap();

    assert_eq!(upload(&plugin, &ctx, &[], "read task a.txt").await.unwrap(), "task file");
    assert_eq!(upload(&plugin, &ctx, &[], "write data note.txt hi").await.unwrap(), "ok");
    assert_eq!(upload(&plugin, &ctx, &[], "read data note.txt").await.unwrap(), "hi");
    refused(upload(&plugin, &ctx, &[], "read task ../config.toml").await);
    refused(upload(&plugin, &ctx, &[], &format!("read task {}", data.join("config.toml").display())).await);
    refused(upload(&plugin, &ctx, &[], "write data ../escape.txt hi").await);
    assert!(link(data, &task.join("linked")), "a junction or symlink to a folder can always be made");
    refused(upload(&plugin, &ctx, &[], "read task linked/config.toml").await);
    if link(&data.join("config.toml"), &task.join("config.toml")) {
        refused(upload(&plugin, &ctx, &[], "read task config.toml").await);
    }

    let without = host.load("files", &["fs:plugin-data"], Limits::default());
    refused(upload(&without, &ctx, &[], "read task a.txt").await);
}

#[tokio::test]
async fn kv_stops_at_the_plugins_limit() {
    let host = Host::new().await;
    let plugin = host.load("store", &[], Limits { kv: 1000, ..Limits::default() });
    assert_eq!(invoke(&plugin, "store", "set a 600").await.unwrap(), "ok");
    let full = invoke(&plugin, "store", "set b 600").await.unwrap_err();
    assert_eq!((full.kind, full.key.as_str()), (ErrorKind::TooLarge, "plugin_kv_full"), "{}", full.detail);
    assert_eq!(invoke(&plugin, "store", "set a 900").await.unwrap(), "ok");
    assert_eq!(invoke(&plugin, "store", "get b").await.unwrap(), "none");
}

struct Count(Arc<AtomicUsize>);

impl tracing::Subscriber for Count {
    fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
        true
    }
    fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        tracing::span::Id::from_u64(1)
    }
    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
    fn event(&self, event: &tracing::Event<'_>) {
        if event.metadata().target().starts_with("rmlx_plugin_host") {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
    }
    fn enter(&self, _: &tracing::span::Id) {}
    fn exit(&self, _: &tracing::span::Id) {}
}

#[tokio::test]
async fn a_log_flood_keeps_twenty_lines_and_one_notice() {
    let host = Host::new().await;
    let plugin = host.load("store", &[], Limits::default());
    let lines = Arc::new(AtomicUsize::new(0));
    let _counting = tracing::subscriber::set_default(Count(Arc::clone(&lines)));
    assert_eq!(invoke(&plugin, "store", "log 25").await.unwrap(), "ok");
    assert_eq!(lines.load(Ordering::Relaxed), 21);
}

struct Waits(Arc<Notify>);

#[async_trait]
impl Asker for Waits {
    async fn ask(&self, _: TaskId, _: Prompt) -> Result<Answer, AskError> {
        self.0.notify_one();
        std::future::pending().await
    }
}

#[tokio::test]
async fn progress_reaches_the_task_and_cancel_ends_a_pending_ask() {
    let (host, env) = (Host::new().await, Env::start().await.unwrap());
    let plugin = host.load("files", &["fs:task"], Limits::default());
    env.file("a.bin", 3000).unwrap();
    env.file("b.bin", 5000).unwrap();
    let ctx = env.ctx();
    let done = upload(&plugin, &ctx, &[("a.bin", 3000), ("b.bin", 5000)], "upload").await.unwrap();
    let progress = ctx.progress.snapshot();
    assert_eq!((done.as_str(), progress.done, progress.total), ("8000", 8000, 8000));

    let asked = Arc::new(Notify::new());
    let ctx = env.ctx_asking(Arc::new(Waits(Arc::clone(&asked))));
    let cancel = async {
        asked.notified().await;
        ctx.cancel.cancel();
    };
    let ask = tokio::time::timeout(Duration::from_secs(30), upload(&plugin, &ctx, &[], "ask"));
    let (ended, ()) = tokio::join!(ask, cancel);
    let error = ended.expect("cancel ends the call").unwrap_err();
    assert_eq!((error.kind, error.key.as_str()), (ErrorKind::Cancelled, "cancelled"), "{}", error.detail);
}

async fn torrent(host: &Host, held: bool) {
    let settled = async {
        while host.store.load::<PluginKv>("resolver:torrent").await.unwrap().is_some() != held {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(10), settled).await.expect("the plugin's torrent");
}

fn url(link: &str) -> Source {
    Source::Url(Secret::new(link))
}

#[tokio::test]
async fn a_cancelled_resolver_cleans_up_without_keeping_the_user_waiting() {
    let (host, env) = (Host::new().await, Env::start().await.unwrap());
    let resolver = PluginResolver::new(Arc::new(host.load("resolver", &[], Limits::default())));
    let (ctx, link) = (env.ctx(), url("https://slow.example.com/a"));
    let cancel = async {
        torrent(&host, true).await;
        ctx.cancel.cancel();
        std::time::Instant::now()
    };
    let (ended, at) = tokio::join!(ctx.cancel.run_until_cancelled(resolver.resolve(&link, &ctx)), cancel);
    assert!(matches!(ended, None | Some(Err(TaskError::Cancelled))), "{ended:?}");
    assert!(at.elapsed() < Duration::from_secs(1));
    torrent(&host, false).await;
}

#[tokio::test]
async fn a_resolver_that_ignores_a_cancel_is_ended_and_gives_its_slot_back() {
    let (host, env) = (Host::new().await, Env::start().await.unwrap());
    let limits = Limits { calls: 1, cleanup: Duration::from_millis(300), ..Limits::default() };
    let resolver = PluginResolver::new(Arc::new(host.load("resolver", &[], limits)));
    let (ctx, link) = (env.ctx(), url("https://stuck.example.com/a"));
    let cancel = async {
        torrent(&host, true).await;
        ctx.cancel.cancel();
    };
    let (ended, ()) = tokio::join!(resolver.resolve(&link, &ctx), cancel);
    assert!(matches!(ended, Err(TaskError::Cancelled)), "{ended:?}");
    let (next, link) = (env.ctx(), url("https://files.example.com/a"));
    let next = tokio::time::timeout(Duration::from_secs(10), resolver.resolve(&link, &next)).await;
    next.expect("the stuck call is gone").unwrap();
}

#[tokio::test]
async fn a_task_waiting_for_a_busy_plugin_can_be_cancelled() {
    let (host, env) = (Host::new().await, Env::start().await.unwrap());
    let plugin = host.load("files", &["fs:task"], Limits { calls: 1, ..Limits::default() });
    let asked = Arc::new(Notify::new());
    let (busy, waiting) = (env.ctx_asking(Arc::new(Waits(Arc::clone(&asked)))), env.ctx());
    let cancel = async {
        asked.notified().await;
        let second = upload(&plugin, &waiting, &[], "read task a.txt");
        waiting.cancel.cancel();
        let ended = tokio::time::timeout(Duration::from_secs(5), second).await;
        busy.cancel.cancel();
        ended
    };
    let (_, ended) = tokio::join!(upload(&plugin, &busy, &[], "ask"), cancel);
    assert_eq!(ended.expect("cancel ends the wait").unwrap_err().kind, ErrorKind::Cancelled);
}

#[tokio::test]
async fn a_tool_runs_only_with_its_grant() {
    let host = Host::new().await;
    let refused_run = host.load("tool", &[], Limits::default());
    refused(invoke(&refused_run, "tool", "helper x").await);
    let granted = host.load("tool", &["run:helper"], Limits::default());
    let missing = invoke(&granted, "tool", "helper x").await.unwrap_err();
    assert_eq!((missing.kind, missing.key.as_str()), (ErrorKind::NotFound, "plugin_tool_missing"));
}

enum Needs {
    Nothing,
    Handle,
    Folder,
    Net,
    Tool,
    Confined,
    Ai,
}

const FUNCTIONS: &[(&str, Needs)] = &[
    ("fs.open", Needs::Folder),
    ("fs.read", Needs::Handle),
    ("fs.write", Needs::Handle),
    ("fs.close", Needs::Handle),
    ("fs.list", Needs::Folder),
    ("fs.remove", Needs::Folder),
    ("http.send", Needs::Net),
    ("ai.complete", Needs::Ai),
    ("run.spawn", Needs::Tool),
    ("kv.get", Needs::Confined),
    ("kv.set", Needs::Confined),
    ("kv.delete", Needs::Confined),
    ("config.get", Needs::Confined),
    ("log.log", Needs::Nothing),
    ("task.progress", Needs::Nothing),
    ("task.ask", Needs::Nothing),
    ("task.cancelled", Needs::Nothing),
];

#[test]
fn the_table_names_every_host_function() {
    let wits = [
        include_str!("../../plugin-api/wit/ai.wit"),
        include_str!("../../plugin-api/wit/config.wit"),
        include_str!("../../plugin-api/wit/fs.wit"),
        include_str!("../../plugin-api/wit/http.wit"),
        include_str!("../../plugin-api/wit/kv.wit"),
        include_str!("../../plugin-api/wit/log.wit"),
        include_str!("../../plugin-api/wit/run.wit"),
        include_str!("../../plugin-api/wit/task.wit"),
    ];
    let mut wit = Vec::new();
    for text in wits {
        let interface = text.lines().find(|l| l.starts_with("interface ")).unwrap();
        let interface = interface.split_whitespace().nth(1).unwrap();
        for (name, _) in text.lines().filter_map(|l| l.trim_start().split_once(": func(")) {
            wit.push(format!("{interface}.{}", name.strip_prefix('%').unwrap_or(name)));
        }
    }
    let mut table: Vec<&str> = FUNCTIONS.iter().map(|(name, _)| *name).collect();
    wit.sort();
    table.sort();
    assert_eq!(wit, table);
}

#[tokio::test]
async fn every_gated_function_is_refused_without_its_permission_and_runs_with_it() {
    let (host, env) = (Host::new().await, Env::start().await.unwrap());
    let ctx = env.ctx();
    std::fs::write(env.folder().join("a.txt"), "task file").unwrap();

    for (approved, granted, other, entries) in
        [(&["fs:task"][..], "task", "data", "a.txt,note.txt"), (&["fs:plugin-data"][..], "data", "task", "note.txt")]
    {
        let plugin = host.load("files", approved, Limits::default());
        assert_eq!(upload(&plugin, &ctx, &[], &format!("write {granted} note.txt hi")).await.unwrap(), "ok");
        assert_eq!(upload(&plugin, &ctx, &[], &format!("read {granted} note.txt")).await.unwrap(), "hi");
        assert_eq!(upload(&plugin, &ctx, &[], &format!("list {granted}")).await.unwrap(), entries);
        assert_eq!(upload(&plugin, &ctx, &[], &format!("remove {granted} note.txt")).await.unwrap(), "ok");
        refused(upload(&plugin, &ctx, &[], &format!("write {other} note.txt hi")).await);
        refused(upload(&plugin, &ctx, &[], &format!("read {other} note.txt")).await);
        refused(upload(&plugin, &ctx, &[], &format!("list {other}")).await);
        refused(upload(&plugin, &ctx, &[], &format!("remove {other} note.txt")).await);
    }

    let manifest = std::fs::read_to_string(Path::new(FIXTURES).join("probe/plugin.toml")).unwrap();
    let manifest = Manifest::parse(&manifest.replace("net:example.com", "net:nope.invalid")).unwrap();
    let denied = host.load_as("probe", "probe", manifest.clone(), &["fs:plugin-data"], Limits::default());
    refused(invoke(&denied, "probe", "http http://nope.invalid/").await);
    let granted = host.load_as("probe", "probe", manifest, &["net:nope.invalid"], Limits::default());
    let failed = invoke(&granted, "probe", "http http://nope.invalid/").await.unwrap_err();
    assert_eq!((failed.kind, failed.key.as_str()), (ErrorKind::Failed, "plugin_failed"), "{}", failed.detail);
}

#[tokio::test]
async fn kv_is_the_plugins_own() {
    let host = Host::new().await;
    let first = host.load("store", &[], Limits::default());
    assert_eq!(invoke(&first, "store", "set a 600").await.unwrap(), "ok");
    let manifest = std::fs::read_to_string(Path::new(FIXTURES).join("store").join("plugin.toml")).unwrap();
    let manifest = Manifest::parse(&manifest.replacen("name = \"store\"", "name = \"store2\"", 1)).unwrap();
    let second = host.load_as("store2", "store", manifest, &[], Limits::default());
    assert_eq!(invoke(&second, "store", "get a").await.unwrap(), "none");
    assert_eq!(invoke(&second, "store", "get store:a").await.unwrap(), "none");
    assert_eq!(invoke(&first, "store", "get a").await.unwrap(), "600");
    assert_eq!(invoke(&second, "store", "log 1").await.unwrap(), "ok");
}

async fn run(plugin: Plugin, args: &str) -> Result<String, TaskError> {
    let actor = Actor { user: UserId(7), surface: Surface::Telegram };
    let command = PluginCommand::all(&Arc::new(plugin)).remove(0);
    command.run(rmlx_types::Invocation { actor, args: args.into(), attachment: None }).await.map(|reply| reply.text)
}

fn key(result: Result<String, TaskError>) -> String {
    match result {
        Err(TaskError::Failed { key, .. }) => key,
        other => format!("{other:?}"),
    }
}

struct Stalled;

#[async_trait]
impl Complete for Stalled {
    async fn complete(&self, _: &Actor, _: &str, _: Option<&str>) -> Result<String, AiError> {
        std::future::pending().await
    }
}

#[tokio::test]
async fn ai_needs_the_owners_grant_runs_as_its_user_and_is_bounded() {
    let fake = Arc::new(FakeComplete::new(Ok("42".into())));
    let host = Host::with_ai(fake.clone()).await;
    let ungranted = host.load("probe", &["fs:plugin-data"], Limits::default());
    assert_eq!(key(run(ungranted, "ai count").await), "plugin_refused");
    assert!(fake.prompts().is_empty());
    assert_eq!(run(host.load("probe", &["ai"], Limits::default()), "ai count").await.unwrap(), "42");
    assert_eq!(fake.actors(), [Actor { user: UserId(7), surface: Surface::Plugin }]);
    assert_eq!(fake.prompts(), ["count"]);
    let schema = format!("ai-schema {}", "x".repeat(9 * 1024));
    assert_eq!(key(run(host.load("probe", &["ai"], Limits::default()), &schema).await), "ai.too_long");
    assert_eq!(fake.prompts(), ["count"]);

    let host = Host::with_ai(Arc::new(FakeComplete::new(Err(AiError::Budget)))).await;
    assert_eq!(key(run(host.load("probe", &["ai"], Limits::default()), "ai count").await), "ai.budget");
    let host = Host::with_ai(Arc::new(Stalled)).await;
    let limits = Limits { ai: Duration::from_millis(50), ..Limits::default() };
    assert_eq!(key(run(host.load("probe", &["ai"], limits), "ai count").await), "ai.failed");
    assert_eq!(key(run(Host::new().await.load("probe", &["ai"], Limits::default()), "ai count").await), "ai.off");
}

#[test]
fn grants_refuse_a_permission_the_manifest_does_not_ask_for() {
    let manifest = Manifest::parse(
        "name = \"probe\"\nversion = \"0.1.0\"\nkind = \"command\"\napi = \"0.1\"\n\n[[commands]]\nname = \"probe\"\n",
    )
    .unwrap();
    assert_eq!(Grants::new(&manifest, &[Permission::Ai]).unwrap_err(), Permission::Ai);
}
