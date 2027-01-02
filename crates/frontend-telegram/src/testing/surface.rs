//! Permission test of every command and button as every role against a hand-written table, so changing a command's
//! operation fails it. `mismatches`, `ops_off_the_table`: the comparisons.

use std::collections::BTreeSet;
use std::time::Duration;

use futures_util::{StreamExt, stream};
use rmlx_engine::access::auth::AuthError;
use rmlx_engine::core::{CoreError, FrontendOp};
use rmlx_store::Identity;
use rmlx_types::{ChatRef, Role, operations};

use crate::client::transport::{Callback, Incoming, Message, MessageRef, Sent, User};
use crate::dispatch::callback::Menu;
use crate::dispatch::handler::{self, Area, Command, Op};
use crate::dispatch::router::Router;
use crate::testing::{Harness, OWNER};
use crate::ui::render::{self, Rendered};

const COMMANDS: &[(&str, Option<Role>, &str)] = &[
    ("start", None, ""),
    ("login", None, "x"),
    (crate::commands::ai::ASK, Some(Role::User), "hello"),
    ("mirror", Some(Role::User), MAGNET),
    ("leech", Some(Role::User), MAGNET),
    ("qbmirror", Some(Role::User), MAGNET),
    ("qbleech", Some(Role::User), MAGNET),
    ("ytdl", Some(Role::User), MAGNET),
    ("ytdlleech", Some(Role::User), MAGNET),
    ("jdmirror", Some(Role::User), MAGNET),
    ("jdleech", Some(Role::User), MAGNET),
    ("nzbmirror", Some(Role::User), MAGNET),
    ("nzbleech", Some(Role::User), MAGNET),
    ("uphoster", Some(Role::User), MAGNET),
    ("zipmirror", Some(Role::User), MAGNET),
    ("unzipmirror", Some(Role::User), MAGNET),
    ("qbzipmirror", Some(Role::User), MAGNET),
    ("qbunzipmirror", Some(Role::User), MAGNET),
    ("ytdlzip", Some(Role::User), MAGNET),
    ("zipleech", Some(Role::User), MAGNET),
    ("unzipleech", Some(Role::User), MAGNET),
    ("qbzipleech", Some(Role::User), MAGNET),
    ("qbunzipleech", Some(Role::User), MAGNET),
    ("ytdlzipleech", Some(Role::User), MAGNET),
    ("seedrlink", Some(Role::User), ""),
    ("clone", Some(Role::User), ""),
    ("count", Some(Role::User), ""),
    ("del", Some(Role::User), ""),
    ("list", Some(Role::User), ""),
    ("search", Some(Role::User), ""),
    ("rss", Some(Role::User), ""),
    ("gdclean", Some(Role::User), ""),
    ("status", Some(Role::User), ""),
    ("cancel", Some(Role::User), "1"),
    ("cancelall", Some(Role::Sudo), ""),
    ("forcestart", Some(Role::Sudo), "1"),
    ("stream", Some(Role::User), "https://t.me/c/1/2"),
    ("authorize", Some(Role::Sudo), "777"),
    ("unauthorize", Some(Role::Sudo), "777"),
    ("addsudo", Some(Role::Owner), "777"),
    ("rmsudo", Some(Role::Owner), "777"),
    ("blacklist", Some(Role::Sudo), "777"),
    ("rmblacklist", Some(Role::Sudo), "777"),
    ("users", Some(Role::Sudo), ""),
    ("broadcast", Some(Role::Sudo), ""),
    ("ping", Some(Role::User), ""),
    ("help", Some(Role::User), ""),
    ("log", Some(Role::Sudo), ""),
    ("stats", Some(Role::User), ""),
    ("memory", Some(Role::Sudo), ""),
    ("restart", Some(Role::Sudo), ""),
    ("restartses", Some(Role::Sudo), ""),
    ("shell", Some(Role::Owner), "echo hi"),
    ("audit", Some(Role::Owner), ""),
    ("exportsession", Some(Role::User), ""),
    ("plugins", Some(Role::Sudo), ""),
    ("usetting", Some(Role::User), ""),
    ("bsetting", Some(Role::Sudo), ""),
    ("lockmysession", Some(Role::User), ""),
    ("addimage", Some(Role::Sudo), "https://a.b/c.jpg"),
    ("images", Some(Role::Sudo), ""),
    ("category", Some(Role::User), "1"),
    ("select", Some(Role::User), "1"),
    ("weblogin", Some(Role::User), ""),
];

const AREAS: &[(&str, Option<Role>, &str)] = &[
    ("start", None, "start:x"),
    ("status", Some(Role::User), "status:x"),
    ("cancelall", Some(Role::Sudo), "cancelall:x"),
    ("multi", Some(Role::User), "multi:x"),
    ("prompt", Some(Role::User), "prompt:x"),
    ("why", Some(Role::User), "why:x"),
    ("dest", Some(Role::User), "dest:x"),
    ("help", Some(Role::User), "help:x"),
    ("log", Some(Role::Sudo), "log:x"),
    ("stats", Some(Role::User), "stats:stbot"),
    ("memory", Some(Role::Sudo), "memory:x"),
    ("restart", Some(Role::Sudo), "restart:x"),
    ("restartses", Some(Role::Sudo), "restartses:x"),
    ("export", Some(Role::User), "export:x"),
    ("plugins", Some(Role::Sudo), "plugins:x"),
    ("userset", Some(Role::User), "userset:x"),
    ("botset", Some(Role::Sudo), "botset:x"),
    ("images", Some(Role::Sudo), "images:x"),
    ("sel", Some(Role::User), "sel:x"),
    ("scat", Some(Role::User), "scat:x"),
    ("store", Some(Role::User), "store:x"),
    ("save", Some(Role::User), "save:copy"),
    ("rss", Some(Role::User), "rss:x"),
    ("torser", Some(Role::User), "torser:x"),
    ("gdlist", Some(Role::User), "gdlist:x"),
    ("gdclean", Some(Role::User), "gdclean:x"),
    ("gdq", Some(Role::User), "gdq:x"),
    ("rcq", Some(Role::User), "rcq:x"),
];

const MAGNET: &str = "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef";
const GROUP: ChatRef = ChatRef { chat: -1_001_000_000_001, thread: None };
const TAG: &str = "feed01";

#[derive(Debug, Clone, Copy)]
enum Caller {
    Owner,
    Sudo,
    User,
    Blacklisted(Role),
    Roleless,
    Anonymous,
}

const CALLERS: [Caller; 7] = [
    Caller::Owner,
    Caller::Sudo,
    Caller::User,
    Caller::Blacklisted(Role::Sudo),
    Caller::Blacklisted(Role::User),
    Caller::Roleless,
    Caller::Anonymous,
];

impl Caller {
    async fn enter(self, h: &Harness) -> Option<i64> {
        let (id, role, blacklisted) = match self {
            Self::Owner => return Some(OWNER),
            Self::Sudo => (102, Role::Sudo, false),
            Self::User => (103, Role::User, false),
            Self::Blacklisted(role) => (104, role, true),
            Self::Roleless => return Some(105),
            Self::Anonymous => return None,
        };
        let (owner, core) = (h.actor(OWNER).await, &h.ctx.core);
        let user = h.actor(id).await.user;
        match role {
            Role::Sudo => core.add_sudo(&owner, None, user).await.unwrap(),
            _ => core.authorize_user(&owner, None, user).await.unwrap(),
        }
        if blacklisted {
            core.blacklist(&owner, None, user, None).await.unwrap();
        }
        Some(id)
    }

    fn refusal(self, need: Option<Role>) -> Option<AuthError> {
        let need = need?;
        let role = match self {
            Self::Owner => Role::Owner,
            Self::Sudo => Role::Sudo,
            Self::User => Role::User,
            Self::Blacklisted(_) => return Some(AuthError::Blacklisted),
            Self::Roleless | Self::Anonymous => return Some(AuthError::NoRole),
        };
        (role < need).then_some(AuthError::Needs(need))
    }
}

async fn outcome(h: &Harness, router: &Router, incoming: Incoming) -> (Vec<Sent>, BTreeSet<String>) {
    let store = rmlx_store::open(h.ctx.data.parent().unwrap(), None, "rmlx").await.unwrap();
    let identities = async || -> BTreeSet<String> {
        store.load_all::<Identity>().await.unwrap().into_iter().map(|i| i.id).collect()
    };
    let before = identities().await;
    if let Some(mut task) = router.handle(&h.ctx, incoming).await
        && tokio::time::timeout(Duration::from_secs(5), &mut task).await.is_err()
    {
        task.abort();
    }
    let created = identities().await.difference(&before).cloned().collect();
    store.close().await;
    (h.fake.take(), created)
}

async fn judge(
    h: &Harness,
    caller: Caller,
    id: Option<i64>,
    need: Option<Role>,
    got: (Vec<Sent>, BTreeSet<String>),
) -> Option<String> {
    let (sent, created) = got;
    let tr = h.ctx.tr(h.actor(OWNER).await.user).await;
    let door = |e: AuthError| render::error(&tr, &CoreError::Auth(e));
    let Some(id) = id else {
        return (!sent.is_empty() || !created.is_empty()).then(|| format!("got {sent:?}, created {created:?}"));
    };
    let Some(refusal) = caller.refusal(need) else {
        let refused =
            [AuthError::NoRole, AuthError::Blacklisted, AuthError::Needs(Role::Sudo), AuthError::Needs(Role::Owner)]
                .map(door);
        let rendered = sent.iter().filter_map(|s| match s {
            Sent::Send { rendered, .. } | Sent::Edit { rendered, .. } | Sent::Answer { rendered, .. } => Some(rendered),
            _ => None,
        });
        let wrong: Vec<&Rendered> = rendered.filter(|r| refused.contains(r)).collect();
        return (!wrong.is_empty()).then(|| format!("refused at the door: {wrong:?}"));
    };
    let (expected, refusal) = (format!("{refusal:?}"), door(refusal));
    let first_contact: BTreeSet<String> =
        matches!(caller, Caller::Roleless).then(|| format!("telegram:{id}")).into_iter().collect();
    let only_refused = match &sent[..] {
        [Sent::Send { reply_to: Some(5), rendered, .. }] | [Sent::Answer { rendered, alert: true, .. }] => {
            *rendered == refusal
        }
        _ => false,
    };
    let multi = h.ctx.multi.lock().unwrap().contains_key(TAG);
    (!only_refused || created != first_contact || !multi)
        .then(|| format!("expected only {expected}, got {sent:?}, created {created:?}, multi tag kept: {multi}"))
}

async fn mismatches(commands: &'static [Command], areas: &'static [Area]) -> Vec<String> {
    let mut wrong = Vec::new();
    let mut cases: Vec<(String, Option<Role>, Option<&str>)> = Vec::new();
    for command in commands {
        let Some(&(_, need, args)) = COMMANDS.iter().find(|(name, ..)| *name == command.names[0]) else {
            wrong.push(format!("/{} has no §21.2 row", command.names[0]));
            continue;
        };
        cases.extend(command.names.iter().map(|name| (format!("/{name} {args}").trim_end().to_owned(), need, None)));
        if command.names.contains(&"c") {
            cases.push((format!("/c_{TAG}"), need, None));
        }
    }
    for area in areas {
        let Some(&(_, need, data)) = AREAS.iter().find(|(name, ..)| *name == area.name) else {
            wrong.push(format!("area {} has no §21.2 row", area.name));
            continue;
        };
        cases.push((data.to_owned(), need, Some(area.name)));
    }
    let all = cases.iter().flat_map(|(what, need, area)| CALLERS.map(|caller| (what, *need, *area, caller)));
    let all = all.filter(|(.., area, caller)| area.is_none() || !matches!(caller, Caller::Anonymous));
    let run = all.map(async |(what, need, area, caller)| {
        let h = Harness::new("SHOW_EXTRA_CMDS = true").await;
        let id = caller.enter(&h).await;
        h.ctx.multi.lock().unwrap().insert(TAG.to_owned(), rmlx_types::UserId(0));
        let from = id.map(|id| User { id, name: "u".into(), username: None, ..User::default() });
        let incoming = match (area, from) {
            (Some(area), Some(from)) => {
                let at = MessageRef { chat: GROUP, id: 50 };
                let expires = h.ctx.clock.now() + Duration::from_secs(60);
                h.ctx.menus.open(GROUP.chat, at.id, Menu { area, owner: None, expires });
                Incoming::Callback(Callback { id: 9, from, message: at, data: what.clone() })
            }
            (_, from) => {
                let mut message = Message::new(MessageRef { chat: GROUP, id: 5 }, what.as_str());
                message.sender = from;
                Incoming::Message(message)
            }
        };
        let got = outcome(&h, &Router::with_tables(commands, areas), incoming).await;
        judge(&h, caller, id, need, got).await.map(|e| format!("{what} as {caller:?}: {e}"))
    });
    wrong.extend(together(run).await);
    wrong
}

async fn together(cases: impl Iterator<Item = impl Future<Output = Option<String>>>) -> Vec<String> {
    stream::iter(cases).buffered(8).collect::<Vec<_>>().await.into_iter().flatten().collect()
}

fn implied(op: Op) -> Option<Role> {
    let role = |name: &str| operations().into_iter().find(|o| o.name == name).map(|o| o.role);
    match op {
        Op::Core(names) => names.iter().filter_map(|n| role(n)).min(),
        Op::Frontend(op) => role(op.name()),
        Op::Open => None,
    }
}

fn ops_off_the_table(commands: &[Command], areas: &[Area]) -> Vec<String> {
    let commands =
        commands.iter().map(|c| (c.names[0], c.op, COMMANDS.iter().find(|r| r.0 == c.names[0]).map(|r| r.1)));
    let areas = areas.iter().map(|a| (a.name, a.op, AREAS.iter().find(|r| r.0 == a.name).map(|r| r.1)));
    commands
        .chain(areas)
        .filter(|(_, op, need)| *need != Some(implied(*op)))
        .map(|(name, op, need)| format!("{name}: {op:?} asks for {:?}, §21.2 says {need:?}", implied(op)))
        .collect()
}

#[test]
fn the_table_names_every_command_and_area_and_their_roles() {
    let names: BTreeSet<&str> = handler::COMMANDS.iter().map(|c| c.names[0]).collect();
    assert_eq!(names, COMMANDS.iter().map(|(name, ..)| *name).collect());
    let areas: BTreeSet<&str> = handler::AREAS.iter().map(|a| a.name).collect();
    assert_eq!(areas, AREAS.iter().map(|(name, ..)| *name).collect());
    let wrong = ops_off_the_table(handler::COMMANDS, handler::AREAS);
    assert!(
        wrong.is_empty(),
        "{}",
        wrong.join(
            "
"
        )
    );
}

#[tokio::test]
async fn every_command_and_button_as_every_caller_matches_the_table() {
    let wrong = mismatches(handler::COMMANDS, handler::AREAS).await;
    assert!(
        wrong.is_empty(),
        "{}",
        wrong.join(
            "
"
        )
    );
}

#[tokio::test]
async fn changing_one_commands_operation_fails_it() {
    let find = |name| *handler::COMMANDS.iter().find(|c| c.names[0] == name).unwrap();
    let mut log = find("log");
    log.op = Op::Frontend(FrontendOp::Ping);
    let wrong = mismatches(Box::leak(Box::new([log])), &[]).await;
    assert!(!wrong.is_empty() && wrong.iter().all(|w| w.starts_with("/log as ")), "{wrong:?}");
    assert_eq!(ops_off_the_table(&[log], &[]).len(), 1);
    let mut authorize = find("authorize");
    authorize.op = Op::Core(&["list_tasks"]);
    assert_eq!(ops_off_the_table(&[authorize], &[]).len(), 1);
}

mod menus;
mod plugins;
mod uploads;
