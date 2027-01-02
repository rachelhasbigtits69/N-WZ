//! Permission test calling every operation and tool as every role, and blacklisted, against a hand-written table of
//! least roles.

#![cfg(test)]

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use futures_util::{StreamExt, stream};
use rmlx_engine::access::auth::{Auth, AuthError};
use rmlx_engine::access::gates::Gates;
use rmlx_engine::clock::SystemClock;
use rmlx_engine::config::settings::Config;
use rmlx_engine::core::ops::Run;
use rmlx_engine::core::streams::Mint;
use rmlx_engine::core::{Core, CoreError, FrontendOp, Parts};
use rmlx_engine::registry::Registry;
use rmlx_engine::runtime::events::Events;
use rmlx_engine::runtime::pipeline::{NoAdvisor, Pipeline};
use rmlx_engine::runtime::prompts::AnswerError;
use rmlx_store::{Blacklist, Identity, User};
use rmlx_types::{
    Accept, Actor, Answer, ChatRef, Destination, DownloadJob, Downloaded, Downloader, EngineHint, Event, MsgRef,
    OptionValue, Origin, Prompt, PromptId, Provider, Role, Settings, Source, Surface, TaskCtx, TaskError, TaskId,
    TaskOptions, TaskSpec, TokenScope, UploadJob, Uploaded, Uploader, UserId, operations, settings,
};
use serde_json::{Value, json};

const TABLE: &[(&str, Role)] = &[
    ("submit", Role::User),
    ("list_tasks", Role::User),
    ("cancel", Role::User),
    ("cancel_all", Role::Sudo),
    ("force_start", Role::Sudo),
    ("answer", Role::User),
    ("get_user_setting", Role::User),
    ("set_user_setting", Role::User),
    ("get_bot_setting", Role::Sudo),
    ("set_bot_setting", Role::Sudo),
    ("authorize_user", Role::Sudo),
    ("unauthorize_user", Role::Sudo),
    ("authorize_chat", Role::Sudo),
    ("unauthorize_chat", Role::Sudo),
    ("blacklist", Role::Sudo),
    ("unblacklist", Role::Sudo),
    ("add_sudo", Role::Owner),
    ("remove_sudo", Role::Owner),
    ("help", Role::User),
    ("ping", Role::User),
    ("stats", Role::User),
    ("stats_system", Role::Sudo),
    ("memory", Role::Sudo),
    ("log", Role::Sudo),
    ("restart", Role::Sudo),
    ("restart_sessions", Role::Sudo),
    ("update", Role::Owner),
    ("shell", Role::Owner),
    ("audit", Role::Owner),
    ("export_session", Role::User),
    ("list_users", Role::Sudo),
    ("broadcast", Role::Sudo),
    ("plugins", Role::Sudo),
    ("plugin_admin", Role::Owner),
    ("web_login", Role::User),
    ("stream", Role::User),
    ("sessions", Role::User),
    ("end_session", Role::User),
    ("tokens", Role::User),
    ("create_token", Role::User),
    ("revoke_token", Role::User),
    ("stream_delete", Role::Sudo),
    ("rename_files", Role::User),
    ("daemon_ui", Role::Owner),
    ("clone", Role::User),
    ("remote_read", Role::User),
    ("remote_delete", Role::User),
    ("remote_clean", Role::User),
    ("rss", Role::User),
    ("rss_all", Role::Sudo),
    ("search", Role::User),
    ("seedr_link", Role::User),
];

const OWNER: UserId = UserId(1);
const TARGET: UserId = UserId(20);

#[derive(Debug, Clone, Copy)]
struct Caller {
    user: UserId,
    role: Option<Role>,
    blacklisted: bool,
}

const CALLERS: [Caller; 7] = [
    Caller { user: OWNER, role: Some(Role::Owner), blacklisted: false },
    Caller { user: UserId(2), role: Some(Role::Sudo), blacklisted: false },
    Caller { user: UserId(3), role: Some(Role::User), blacklisted: false },
    Caller { user: OWNER, role: Some(Role::Owner), blacklisted: true },
    Caller { user: UserId(4), role: Some(Role::Sudo), blacklisted: true },
    Caller { user: UserId(5), role: Some(Role::User), blacklisted: true },
    Caller { user: UserId(9), role: None, blacklisted: false },
];

struct Asks;

impl Provider for Asks {
    fn id(&self) -> &str {
        "asks"
    }
}

#[async_trait]
impl Downloader for Asks {
    fn accepts(&self, _: &Source, _: &EngineHint) -> Accept {
        Accept::Yes(1)
    }
    async fn download(&self, _: &DownloadJob, ctx: &TaskCtx) -> Result<Downloaded, TaskError> {
        ctx.ask(Prompt::choose("q", vec!["a".into()])).await?;
        std::future::pending().await
    }
}

#[async_trait]
impl Uploader for Asks {
    fn accepts(&self, _: &Destination) -> Accept {
        Accept::Yes(1)
    }
    async fn upload(&self, _: &UploadJob, _: &TaskCtx) -> Result<Uploaded, TaskError> {
        Ok(Uploaded::default())
    }
}

struct Setup {
    _dir: tempfile::TempDir,
    store: Arc<dyn rmlx_store::Store>,
    core: Core,
    task: TaskId,
    prompt: PromptId,
}

fn spec(owner: UserId) -> TaskSpec {
    TaskSpec {
        owner,
        origin: Origin::Api { token: 1 },
        source: Source::Magnet("magnet:?xt=urn:btih:abc".into()),
        engine: EngineHint::Auto,
        opts: TaskOptions::default(),
        dest: Destination::Mega,
    }
}

fn actor(user: UserId) -> Actor {
    Actor { user, surface: Surface::Api }
}

async fn setup(caller: Caller) -> Setup {
    let dir = tempfile::tempdir().unwrap();
    let store = rmlx_store::open(dir.path(), None, "rmlx").await.unwrap();
    store.save(&Identity { id: "telegram:101".into(), user: OWNER }).await.unwrap();
    let record = |id, role: Option<Role>, blacklisted: bool| User {
        id,
        authorized: role == Some(Role::User),
        sudo: role == Some(Role::Sudo),
        web: role == Some(Role::User),
        blacklist: blacklisted.then_some(Blacklist::Forever),
        settings: BTreeMap::new(),
        session: None,
        verified: None,
    };
    for c in CALLERS.iter().filter(|c| c.role.is_some_and(|r| r != Role::Owner)) {
        store.save(&record(c.user, c.role, c.blacklisted)).await.unwrap();
    }
    if caller.user == OWNER && caller.blacklisted {
        store.save(&record(OWNER, None, true)).await.unwrap();
    }
    let env = HashMap::from([("OWNER_ID".to_owned(), "101".to_owned())]);
    let config = Arc::new(Config::load(Arc::clone(&store), settings(), "", &env).await.unwrap());
    let mut downloaders = Registry::<dyn Downloader>::new([]);
    downloaders.register(Arc::new(Asks));
    let mut uploaders = Registry::<dyn Uploader>::new([]);
    uploaders.register(Arc::new(Asks));
    let core = Core::new(Parts {
        store: Arc::clone(&store),
        auth: Auth::new(Arc::clone(&store), config.clone() as Arc<dyn Settings>, Arc::new(SystemClock)),
        config,
        gates: Gates::new(vec![]),
        resolvers: rmlx_engine::registry::Registry::new([]),
        downloaders,
        uploaders,
        cloners: rmlx_engine::registry::Registry::new([]),
        search: rmlx_engine::registry::Registry::new([]),
        remotes: rmlx_engine::registry::Registry::new([]),
        accounts: rmlx_engine::registry::Registry::new([]),
        seedr_links: None,
        pipeline: Pipeline::new(vec![], Arc::new(NoAdvisor)),
        media: rmlx_engine::core::Media::default(),
        events: Arc::new(Events::new(64)),
        prompt_timeout: Duration::from_secs(600),
        downloads: dir.path().join("downloads"),
        clock: Arc::new(SystemClock),
    })
    .unwrap();
    let mut rx = core.events();
    let task = core.submit(&actor(OWNER), None, spec(caller.user)).await.unwrap();
    let asked = async {
        loop {
            if let Event::Prompt { id, .. } = *rx.recv().await.unwrap() {
                break id;
            }
        }
    };
    let prompt = tokio::time::timeout(Duration::from_secs(10), asked).await.unwrap();
    Setup { _dir: dir, store, core, task, prompt }
}

async fn call(s: &Setup, op: &str, who: &Actor) -> Result<(), CoreError> {
    let core = &s.core;
    let chat = ChatRef { chat: -100, thread: None };
    let queue_all = || Some(OptionValue::Int(1));
    let allow = async |op| core.allow(who, None, op).await.map(drop);
    match op {
        "submit" => core.submit(who, None, spec(who.user)).await.map(drop),
        "list_tasks" => core.list(who, None, false).await.map(drop),
        "cancel" => core.cancel(who, None, s.task).await,
        "cancel_all" => core.cancel_all(who, None).await.map(drop),
        "force_start" => core.force_start(who, None, s.task, None).await,
        "answer" => core.answer(who, None, s.prompt, Answer::Chosen(0)).await,
        "get_user_setting" => core.user_setting(who, None, "DEFAULT_LANG").await.map(drop),
        "set_user_setting" => {
            core.set_user_setting(who, None, "DEFAULT_LANG", Some(OptionValue::Str("bn".into()))).await
        }
        "get_bot_setting" => core.bot_setting(who, None, "QUEUE_ALL").await.map(drop),
        "set_bot_setting" => core.set_bot_setting(who, None, "QUEUE_ALL", queue_all()).await,
        "authorize_user" => core.authorize_user(who, None, TARGET).await,
        "unauthorize_user" => core.unauthorize_user(who, None, TARGET).await,
        "authorize_chat" => core.authorize_chat(who, None, chat).await,
        "unauthorize_chat" => core.unauthorize_chat(who, None, chat).await,
        "blacklist" => core.blacklist(who, None, TARGET, Some(5)).await,
        "unblacklist" => core.unblacklist(who, None, TARGET).await,
        "add_sudo" => core.add_sudo(who, None, TARGET).await,
        "remove_sudo" => core.remove_sudo(who, None, TARGET).await,
        "help" => allow(FrontendOp::Help).await,
        "ping" => allow(FrontendOp::Ping).await,
        "stats" => allow(FrontendOp::Stats).await,
        "stats_system" => allow(FrontendOp::StatsSystem).await,
        "memory" => allow(FrontendOp::Memory).await,
        "log" => allow(FrontendOp::Log).await,
        "restart" => allow(FrontendOp::Restart).await,
        "restart_sessions" => allow(FrontendOp::RestartSessions).await,
        "update" => allow(FrontendOp::Update).await,
        "shell" => allow(FrontendOp::Shell).await,
        "export_session" => allow(FrontendOp::ExportSession).await,
        "audit" => core.audit_log(who, None, 1).await.map(drop),
        "list_users" => core.users(who, None).await.map(drop),
        "broadcast" => core.pm_users(who, None).await.map(drop),
        "plugins" => built_in(core.plugins_list(who, None).await),
        "plugin_admin" => built_in(core.plugins_enable(who, None, "imdb").await),
        "web_login" => core.web_login(who, None).await.map(drop),
        "stream" => core.stream_mint(who, None, MsgRef { chat: -100, message: 1 }, Mint::default()).await.map(drop),
        "sessions" => core.sessions(&web(who)).await.map(drop),
        "end_session" => no_such_record(core.end_session(&web(who), "nope").await, "web_auth.no_session"),
        "tokens" => core.tokens(&web(who)).await.map(drop),
        "create_token" => core.create_token(&web(who), TokenScope::Read, "t", None).await.map(drop),
        "revoke_token" => no_such_record(core.revoke_token(&web(who), "nope").await, "web_auth.no_token"),
        "stream_delete" => core.stream_delete(who, None, "nope").await.map(drop),
        "rename_files" => match core.rename_files(who, None, s.prompt, &[]).await {
            Err(CoreError::Answer(AnswerError::Ended)) | Err(CoreError::Upload(_)) => Ok(()),
            other => other,
        },
        "daemon_ui" => core.allow_ops(who, None, &["daemon_ui"]).await.map(drop),
        "clone" => core.allow_ops(who, None, &["clone"]).await.map(drop),
        "remote_read" => core.allow_ops(who, None, &["remote_read"]).await.map(drop),
        "remote_delete" => core.allow_ops(who, None, &["remote_delete"]).await.map(drop),
        "remote_clean" => core.allow_ops(who, None, &["remote_clean"]).await.map(drop),
        "rss" => core.allow_ops(who, None, &["rss"]).await.map(drop),
        "rss_all" => core.allow_ops(who, None, &["rss_all"]).await.map(drop),
        "search" => core.allow_ops(who, None, &["search"]).await.map(drop),
        "seedr_link" => core.allow_ops(who, None, &["seedr_link"]).await.map(drop),
        other => panic!("operation `{other}` has no door call in this test: add one"),
    }
}

fn built_in<T>(result: Result<T, CoreError>) -> Result<(), CoreError> {
    match result {
        Err(CoreError::NoPlugins) | Ok(_) => Ok(()),
        Err(e) => Err(e),
    }
}

fn web(who: &Actor) -> Actor {
    Actor { surface: Surface::Web, ..*who }
}

fn no_such_record(result: Result<(), CoreError>, key: &'static str) -> Result<(), CoreError> {
    match result {
        Err(CoreError::Refused(r)) if r.key == key => Ok(()),
        other => other,
    }
}

#[test]
fn the_table_covers_every_declared_operation() {
    let table: BTreeSet<_> = TABLE.iter().map(|(name, _)| *name).collect();
    let declared: BTreeSet<_> = operations().into_iter().map(|op| op.name).collect();
    assert_eq!(table, declared.iter().map(String::as_str).collect());
    for op in operations() {
        let (_, need) = TABLE.iter().find(|(name, _)| *name == op.name).unwrap();
        assert_eq!(op.role, *need, "`{}` is declared for {:?}; §21.2 says {need:?}", op.name, op.role);
    }
}

async fn close(s: Setup) {
    drop(s.core.stop_tasks());
    drop(s.core);
    let gone = async {
        while Arc::strong_count(&s.store) > 1 {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(10), gone).await.expect("a task driver kept the store");
}

#[tokio::test]
async fn every_operation_as_every_role_matches_the_table() {
    let all = TABLE.iter().flat_map(|row| CALLERS.map(|caller| (row, caller)));
    let run = all.map(async |(&(op, need), caller)| {
        let s = setup(caller).await;
        let result = call(&s, op, &actor(caller.user)).await;
        close(s).await;
        let expected = match caller.role {
            None => Err(AuthError::NoRole.key()),
            Some(role) if caller.blacklisted && role != Role::Owner => Err(AuthError::Blacklisted.key()),
            Some(role) if role < need => Err(AuthError::Needs(need).key()),
            Some(_) => Ok(()),
        };
        let got = match &result {
            Ok(()) => Ok(()),
            Err(e) => Err(e.key()),
        };
        (got != expected).then(|| format!("{op} as {caller:?}: expected {expected:?}, got {result:?}"))
    });
    let wrong = together(run).await;
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

async fn together(cases: impl Iterator<Item = impl Future<Output = Option<String>>>) -> Vec<String> {
    stream::iter(cases).buffered(8).collect::<Vec<_>>().await.into_iter().flatten().collect()
}

fn tool_input(s: &Setup, tool: &str) -> Value {
    match tool {
        "search" => json!({"query": "x"}),
        "get_user_setting" => json!({"key": "AS_DOCUMENT"}),
        "set_user_setting" => json!({"key": "AS_DOCUMENT", "value": "true"}),
        "get_bot_setting" => json!({"key": "QUEUE_ALL"}),
        "set_bot_setting" => json!({"key": "QUEUE_ALL", "value": "1"}),
        "submit" => json!({"link": "magnet:?xt=urn:btih:abc"}),
        "answer" => json!({"prompt": s.prompt.0, "picks": [0]}),
        "cancel" | "force_start" => json!({"task": s.task.0}),
        _ => json!({}),
    }
}

#[tokio::test]
async fn every_tool_as_every_role_matches_the_table() {
    let auth = [AuthError::NoRole.key(), AuthError::Blacklisted.key(), AuthError::Needs(Role::Sudo).key()];
    let owner = setup(CALLERS[0]).await;
    let tools: Vec<_> =
        owner.core.tools(&actor(OWNER), &Origin::Api { token: 1 }).await.iter().map(|t| t.name).collect();
    close(owner).await;
    assert_eq!(tools.len(), 11, "{tools:?}");
    let all = tools.into_iter().flat_map(|tool| CALLERS.map(|caller| (tool, caller)));
    let run = all.map(async |(tool, caller)| {
        let need = TABLE.iter().find(|(name, _)| *name == tool).map(|(_, need)| *need).unwrap();
        let s = setup(caller).await;
        let (who, input) = (actor(caller.user), tool_input(&s, tool));
        let calling = s.core.call(&who, &Origin::Api { token: 1 }, tool, input, Run::Ask);
        let result = tokio::time::timeout(Duration::from_millis(300), calling).await.unwrap_or(Ok(Value::Null));
        close(s).await;
        let expected = match caller.role {
            None => Some(AuthError::NoRole.key()),
            Some(role) if caller.blacklisted && role != Role::Owner => Some(AuthError::Blacklisted.key()),
            Some(role) if role < need => Some(AuthError::Needs(need).key()),
            Some(_) => None,
        };
        let got = result.as_ref().err().map(CoreError::key).filter(|key| auth.contains(key));
        (got != expected).then(|| format!("{tool} as {caller:?}: expected {expected:?}, got {result:?}"))
    });
    let wrong = together(run).await;
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[path = "permissions/owner_storage.rs"]
mod owner_storage;
