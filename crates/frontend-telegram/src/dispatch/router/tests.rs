//! Tests command resolution, doors and roles, what `/weblogin` answers without one, menu press checks, the buttons
//! that open a command, the rate limit and plugin routing.

use std::sync::Arc;

use async_trait::async_trait;
use rmlx_types::{ChatRef, Command, CommandSpec, Invocation, Provider, Reply, Response, Role, TaskError};

use rmlx_engine::core::FrontendOp;

use super::{Router, Target};
use crate::client::transport::{Callback, Incoming, Message, MessageRef, Sent, User};
use crate::dispatch::callback::Menu;
use crate::dispatch::handler::{Area, Call, Command as Builtin, Ctx, Handled, Op, Press};
use crate::testing::{Harness, OWNER};
use crate::ui::render::{Kind, Media, Rendered};

const USER: i64 = 7;

fn message(chat: i64, sender: Option<i64>, text: &str) -> Message {
    let mut m = Message::new(MessageRef { chat: ChatRef { chat, thread: None }, id: 5 }, text);
    m.sender = sender.map(|id| User { id, name: "u".into(), username: None, ..User::default() });
    m
}

async fn sent(h: &Harness, router: &Router, incoming: Incoming) -> Vec<String> {
    if let Some(task) = router.handle(&h.ctx, incoming).await {
        task.await.unwrap();
    }
    h.fake
        .take()
        .into_iter()
        .map(|s| match s {
            Sent::Send { rendered, .. } | Sent::Edit { rendered, .. } => rendered.text(),
            Sent::Answer { rendered, alert, .. } => format!("{}{}", if alert { "!" } else { "" }, rendered.text()),
            other => format!("{other:?}"),
        })
        .collect()
}

async fn says(h: &Harness, router: &Router, chat: i64, sender: Option<i64>, text: &str) -> Vec<String> {
    sent(h, router, Incoming::Message(message(chat, sender, text))).await
}

#[derive(Debug)]
struct Fake(&'static str, &'static [&'static str]);

impl Provider for Fake {
    fn id(&self) -> &str {
        self.0
    }
}

#[async_trait]
impl Command for Fake {
    fn spec(&self) -> CommandSpec {
        let aliases = self.1.iter().map(|&a| a.into()).collect();
        CommandSpec {
            description: String::new(),
            usage: String::new(),
            name: self.0.into(),
            aliases,
            role: Role::User,
            pending: None,
            needs_input: false,
            attachment: None,
            ai: false,
        }
    }

    async fn run(&self, invocation: Invocation) -> Result<Reply, TaskError> {
        Ok(Reply { text: invocation.args, ..Reply::default() })
    }

    async fn press(&self, _: rmlx_types::Press) -> Result<Response, TaskError> {
        Ok(Response::default())
    }
}

#[derive(Debug)]
struct Echo {
    role: Role,
    file: Option<std::path::PathBuf>,
}

impl Provider for Echo {
    fn id(&self) -> &str {
        "echo"
    }
}

#[async_trait]
impl Command for Echo {
    fn spec(&self) -> CommandSpec {
        CommandSpec {
            description: String::new(),
            usage: String::new(),
            name: "echo".into(),
            aliases: vec![],
            role: self.role,
            pending: None,
            needs_input: false,
            attachment: None,
            ai: false,
        }
    }

    async fn run(&self, invocation: Invocation) -> Result<Reply, TaskError> {
        let data = if invocation.args == "foreign" { "other:again" } else { "echo:again" };
        if invocation.args == "fail" {
            return Err(TaskError::failed("x", "boom"));
        }
        Ok(Reply {
            text: format!("<b>{}</b>", invocation.args),
            buttons: vec![vec![rmlx_types::Button { text: "Again".into(), data: data.into(), url: None }]],
            file: self.file.clone(),
            photo: None,
        })
    }

    async fn press(&self, _: rmlx_types::Press) -> Result<Response, TaskError> {
        Ok(Response::default())
    }
}

fn router() -> Router {
    let mut router = Router::new();
    router.add_plugin(Arc::new(Fake("imdb", &["im"]))).unwrap();
    router
}

fn resolve(router: &Router, text: &str, suffix: &str) -> Option<(String, String)> {
    let (target, args) = router.resolve(text, suffix, Some("rmlx_bot"))?;
    let name = match target {
        Target::Builtin(_, name) => name.to_owned(),
        Target::Plugin(plugin) => plugin.id().to_owned(),
    };
    Some((name, args))
}

#[test]
fn names_aliases_and_suffixes_resolve_as_wzml_x_does() {
    let r = router();
    let cases = [
        ("/mirror https://a.b  -n x ", "", Some(("mirror", "https://a.b  -n x"))),
        ("/m\nhttps://a.b", "", Some(("m", "https://a.b"))),
        ("/mirror", "1", None),
        ("/mirror1", "1", Some(("mirror", ""))),
        ("/m1", "1", Some(("m", ""))),
        ("/mirror1", "", None),
        ("/Mirror", "", None),
        ("/s1", "1", Some(("s", ""))),
        ("/statusall", "1", Some(("statusall", ""))),
        ("/statusall1", "1", None),
        ("/restartall1", "1", None),
        ("/start1", "1", None),
        ("/login1 pass", "1", None),
        ("/start x", "1", Some(("start", "x"))),
        ("/ping@rmlx_bot", "", Some(("ping", ""))),
        ("/ping@RMLX_Bot", "", Some(("ping", ""))),
        ("/ping1@rmlx_bot", "1", Some(("ping", ""))),
        ("/ping@other_bot", "", None),
        ("/c_7 extra", "", Some(("c", "7"))),
        ("/c1_ab12", "1", Some(("c", "ab12"))),
        ("/c_", "", None),
        ("/c_7", "1", None),
        ("/sel1_ab12", "1", Some(("sel", "ab12"))),
        ("/call", "", Some(("call", ""))),
        ("/imdb Dune", "", Some(("imdb", "Dune"))),
        ("/im1 Dune", "1", Some(("imdb", "Dune"))),
        ("/imdb", "1", None),
        ("/statusall", "", Some(("statusall", ""))),
        ("/nope", "", None),
        ("ping", "", None),
        ("/", "", None),
        ("", "", None),
    ];
    for (text, suffix, want) in cases {
        let want = want.map(|(n, a)| (n.to_owned(), a.to_owned()));
        assert_eq!(resolve(&r, text, suffix), want, "{text:?} with suffix {suffix:?}");
    }
    assert!(router().resolve("/ping@rmlx_bot", "", None).is_none(), "a username we can't confirm isn't ours");
}

#[test]
fn a_plugin_command_that_clashes_is_refused_whole() {
    let mut r = router();
    for (name, aliases, taken) in [
        ("mirror", &[][..], "mirror"),
        ("films", &["m"][..], "m"),
        ("movie", &["im"][..], "im"),
        ("imdb", &[][..], "imdb"),
        ("c_x", &[][..], "c_x"),
        ("sel_x", &[][..], "sel_x"),
    ] {
        let err = r.add_plugin(Arc::new(Fake(name, aliases))).unwrap_err();
        assert_eq!(err.0, taken);
    }
    assert_eq!(resolve(&r, "/films", ""), None, "a refused plugin adds none of its names");
    r.add_plugin(Arc::new(Fake("tmdb", &["tm"]))).unwrap();
    assert_eq!(resolve(&r, "/tm x", ""), Some(("tmdb".into(), "x".into())));
}

fn ran(ctx: Arc<Ctx>, call: Call) -> Handled {
    Box::pin(async move {
        let said = format!("ran {} {:?} {}", call.name, call.role, call.args);
        ctx.reply(&call.message, &Rendered::from(said.trim_end())).await?;
        Ok(())
    })
}

fn pressed(ctx: Arc<Ctx>, press: Press) -> Handled {
    Box::pin(async move {
        ctx.transport
            .answer(press.callback.id, &Rendered::from(format!("ran {} {:?}", press.data, press.role)), false)
            .await?;
        Ok(())
    })
}

const COMMANDS: &[Builtin] = &[
    Builtin { names: &["start"], op: Op::Open, run: ran },
    Builtin { names: &["tasks", "t"], op: Op::Core(&["list_tasks"]), run: ran },
    Builtin { names: &["log"], op: Op::Frontend(FrontendOp::Log), run: ran },
];

const AREAS: &[Area] = &[
    Area { name: "status", op: Op::Core(&["list_tasks"]), run: pressed },
    Area { name: "log", op: Op::Frontend(FrontendOp::Log), run: pressed },
];

fn tables() -> Router {
    Router::with_tables(COMMANDS, AREAS)
}

#[tokio::test]
async fn only_new_messages_with_a_sender_run_commands() {
    let (h, r) = (Harness::new("").await, tables());
    let mut edited = message(OWNER, Some(OWNER), "/log x");
    edited.edited = true;
    assert!(sent(&h, &r, Incoming::Message(edited)).await.is_empty(), "an edit runs nothing");
    assert!(says(&h, &r, -100, None, "/log x").await.is_empty(), "an anonymous admin gets nothing");
    assert_eq!(says(&h, &r, OWNER, Some(OWNER), "/log x").await, ["ran log Some(Owner) x"]);
}

#[tokio::test]
async fn the_door_runs_before_a_frontend_command_and_a_refusal_is_one_reply() {
    let (h, r) = (Harness::new("").await, tables());
    let owner = h.actor(OWNER).await;
    h.ctx.core.blacklist(&owner, None, h.actor(USER).await.user, None).await.unwrap();
    assert_eq!(says(&h, &r, USER, Some(USER), "/log").await, ["You are blocked from using this bot."]);
    assert_eq!(says(&h, &r, 8, Some(8), "/log").await, [NO_ROLE]);
    assert_eq!(says(&h, &r, 8, Some(8), "/t 3").await, [NO_ROLE], "a core command passes the door before it runs");
    assert_eq!(says(&h, &r, OWNER, Some(OWNER), "/t 3").await, ["ran t Some(Owner) 3"]);
    assert_eq!(says(&h, &r, 8, Some(8), "/start").await, ["ran start None"]);
}

#[tokio::test]
async fn text_that_isnt_a_command_reaches_the_users_wait() {
    let (h, r) = (Harness::new("").await, Router::new());
    let ctx = h.ctx.clone();
    let waiting = tokio::spawn(async move { ctx.waiters.next(USER, USER, std::time::Duration::from_secs(5)).await });
    let mut tries = 0;
    while !waiting.is_finished() && tries < 100 {
        assert!(says(&h, &r, USER, Some(USER), "a session string").await.is_empty());
        tokio::task::yield_now().await;
        tries += 1;
    }
    assert_eq!(waiting.await.unwrap().map(|m| m.text).as_deref(), Some("a session string"));
}

const NO_ROLE: &str = "You can't use this bot yet. Ask its owner for access.";

async fn press(h: &Harness, r: &Router, from: i64, data: &str) -> Vec<String> {
    let message = MessageRef { chat: ChatRef { chat: USER, thread: None }, id: 50 };
    let from = User { id: from, name: "u".into(), username: None, ..User::default() };
    sent(h, r, Incoming::Callback(Callback { id: 9, from, message, data: data.into() })).await
}

#[tokio::test]
async fn a_press_runs_only_on_its_own_live_menu_and_through_the_door() {
    let (h, r) = (Harness::new("").await, tables());
    let open = |area| {
        let expires = h.ctx.clock.now() + std::time::Duration::from_secs(60);
        h.ctx.menus.open(USER, 50, Menu { area, owner: None, expires });
    };
    let alert = |text: &str| vec![format!("!{text}")];
    open("status");
    assert_eq!(press(&h, &r, USER, "status:ref").await, alert(NO_ROLE), "the door, for a core area too");
    assert_eq!(press(&h, &r, OWNER, "status:ref").await, ["ran status:ref Some(Owner)"]);
    assert_eq!(
        press(&h, &r, USER, "log:disp").await,
        alert("This button doesn't work anymore. Send the command again."),
        "forged"
    );
    h.clock.advance(std::time::Duration::from_secs(60));
    assert_eq!(press(&h, &r, USER, "status:ref").await, alert("This menu is too old. Send the command again."));
    open("log");
    assert_eq!(press(&h, &r, USER, "log:disp").await, alert(NO_ROLE), "the door");
    assert_eq!(press(&h, &r, OWNER, "log:disp").await, ["ran log:disp Some(Owner)"]);
}

#[tokio::test(start_paused = true)]
async fn the_command_over_the_rate_limit_gets_one_notice_then_nothing_runs() {
    let (h, r) = (Harness::new("").await, tables());
    for _ in 0..crate::dispatch::limits::MAX {
        assert_eq!(says(&h, &r, 8, Some(8), "/t").await, [NO_ROLE]);
    }
    assert_eq!(says(&h, &r, 8, Some(8), "/t").await, ["You are sending commands too fast. Wait 10 s."]);
    assert!(says(&h, &r, 8, Some(8), "/t").await.is_empty());
    assert_eq!(says(&h, &r, 9, Some(9), "/t").await, [NO_ROLE], "another user isn't limited");
    tokio::time::advance(crate::dispatch::limits::WINDOW).await;
    assert_eq!(says(&h, &r, 8, Some(8), "/t").await, [NO_ROLE]);
}

#[tokio::test]
async fn a_plugin_command_runs_through_its_roles_door_and_its_reply_is_rendered() {
    let h = Harness::new("").await;
    let dir = h.ctx.data.join("plugins").join("echo");
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("report.txt");
    std::fs::write(&file, b"hello").unwrap();
    let mut r = tables();
    r.add_plugin(Arc::new(Echo { role: Role::Sudo, file: Some(file) })).unwrap();
    assert_eq!(says(&h, &r, 8, Some(8), "/echo hi").await, [NO_ROLE]);
    r.handle(&h.ctx, Incoming::Message(message(OWNER, Some(OWNER), "/echo <hi>"))).await.unwrap().await.unwrap();
    let [Sent::Send { rendered, .. }] = &h.fake.take()[..] else { panic!() };
    assert_eq!((rendered.text(), rendered.entities()[0].kind.clone()), ("<hi>".into(), Kind::Bold));
    assert_eq!(rendered.keyboard()[0][0].text, "Again");
    let Some(Media::Document { name, data }) = rendered.media() else { panic!() };
    assert_eq!((name.as_str(), data.as_slice()), ("report.txt", &b"hello"[..]));
    assert_eq!(
        says(&h, &r, OWNER, Some(OWNER), "/echo foreign").await,
        ["The echo plugin gave an answer that the bot can't show."]
    );
    assert_eq!(
        says(&h, &r, OWNER, Some(OWNER), "/echo fail").await,
        ["The echo plugin couldn't answer. Try again later."]
    );
}

#[tokio::test]
async fn a_press_on_a_plugins_menu_reaches_the_plugin_and_its_area_elsewhere_is_forged() {
    let h = Harness::new("").await;
    let mut r = tables();
    r.add_plugin(Arc::new(Echo { role: Role::Sudo, file: None })).unwrap();
    let open = |area| {
        let expires = h.ctx.clock.now() + std::time::Duration::from_secs(60);
        h.ctx.menus.open(USER, 50, Menu { area, owner: None, expires });
    };
    open("echo");
    assert_eq!(press(&h, &r, USER, "echo:again").await, [format!("!{NO_ROLE}")], "the plugin's role door");
    assert_eq!(press(&h, &r, OWNER, "echo:again").await, [""], "answered by the plugin");
    open("status");
    assert_eq!(
        press(&h, &r, OWNER, "echo:again").await,
        ["!This button doesn't work anymore. Send the command again."]
    );
    assert!(r.add_plugin(Arc::new(Fake("status", &[]))).is_err(), "a plugin can't take a built-in area");
}

#[tokio::test]
async fn usetting_in_pm_lets_in_a_member_of_an_authorized_channel_only() {
    let (h, r) = (Harness::new("AUTHORIZED_CHATS = \"-1001234567890\"").await, Router::new());
    let refused = says(&h, &r, USER, Some(USER), "/usetting").await;
    assert!(!refused.concat().contains("⧉ Settings"), "{refused:?}");
    h.fake.add_member(-1_001_234_567_890, USER);
    let menu = says(&h, &r, USER, Some(USER), "/usetting").await;
    assert!(menu.concat().starts_with("⧉ Settings"), "{menu:?}");
}

#[tokio::test]
async fn weblogin_without_a_role_tells_the_person_what_to_ask_for() {
    let (h, r) = (Harness::new("CMD_SUFFIX = \"1\"\nBASE_URL = \"https://rmlx.example\"").await, Router::new());
    let owner = h.actor(OWNER).await;
    h.ctx.core.authorize_chat(&owner, None, ChatRef { chat: -100, thread: None }).await.unwrap();
    assert_eq!(
        says(&h, &r, USER, Some(USER), "/weblogin1").await,
        ["Web sign-in is given to each person. Your Telegram id is 7.\n\
          Ask the owner or a sudo user to send /authorize1 7 -web, then send /weblogin1 again."]
    );
    assert_eq!(says(&h, &r, USER, Some(USER), "/stats1").await, [NO_ROLE], "only /weblogin explains itself");
    assert_eq!(says(&h, &r, -200, Some(USER), "/weblogin1").await, [NO_ROLE], "and never in a group");
    let user = h.actor(USER).await.user;
    h.ctx.core.authorize_user(&owner, None, user).await.unwrap();
    let bot_only = says(&h, &r, USER, Some(USER), "/weblogin1").await;
    assert!(bot_only.concat().contains("/authorize1 7 -web"), "{bot_only:?}");
    h.ctx.core.set_web(&owner, None, user, true).await.unwrap();
    let link = says(&h, &r, USER, Some(USER), "/weblogin1").await;
    assert!(link.concat().starts_with("⧉ Sign in"), "{link:?}");
    h.ctx.core.blacklist(&owner, None, user, None).await.unwrap();
    assert_eq!(says(&h, &r, USER, Some(USER), "/weblogin1").await, ["You are blocked from using this bot."]);
}

#[tokio::test]
async fn a_button_opens_only_the_listed_commands_with_the_pressers_own_rights() {
    let h = Harness::new("").await;
    let r = router();
    let typed = says(&h, &r, OWNER, Some(OWNER), "/usetting").await;
    let pressed = press(&h, &r, OWNER, "run:cmd:usetting").await;
    assert_eq!(pressed.iter().filter(|text| !text.is_empty()).collect::<Vec<_>>(), typed.iter().collect::<Vec<_>>());
    let stranger = press(&h, &r, USER, "run:cmd:status").await;
    assert!(stranger.iter().any(|text| text == NO_ROLE), "{stranger:?}");
    for name in ["shell", "restart", "bsetting", "us", "nope", ""] {
        assert!(press(&h, &r, OWNER, &format!("run:cmd:{name}")).await.is_empty(), "{name}");
    }
}
