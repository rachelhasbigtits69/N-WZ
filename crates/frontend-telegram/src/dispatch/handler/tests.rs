//! Tests waits, restart requests and that every command and operation is in the tables.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use rmlx_types::ChatRef;

use rmlx_types::operations;

use super::{AREAS, COMMANDS, Op, Waiters};
use crate::client::transport::{Message, MessageRef, User};
use crate::dispatch::callback::Data;
use crate::testing::{Harness, OWNER};

#[tokio::test]
async fn a_wait_gets_only_its_users_next_message_in_its_chat() {
    let waiters = Arc::new(Waiters::default());
    let from = |chat: i64, user: i64| {
        let mut m = Message::new(MessageRef { chat: ChatRef { chat, thread: None }, id: 1 }, "hi");
        m.sender = Some(User { id: user, name: "u".into(), username: None, ..User::default() });
        m
    };
    let waiting = tokio::spawn({
        let waiters = Arc::clone(&waiters);
        async move { waiters.next(OWNER, OWNER, Duration::from_secs(5)).await }
    });
    while waiters.offer(from(OWNER, OWNER)).is_some() {
        tokio::task::yield_now().await;
    }
    assert!(waiting.await.unwrap().is_some());
    assert!(waiters.offer(from(OWNER, OWNER)).is_some(), "nobody waits any more");

    let other = tokio::spawn({
        let waiters = Arc::clone(&waiters);
        async move { waiters.next(OWNER, OWNER, Duration::from_secs(5)).await }
    });
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(waiters.offer(from(OWNER, 7)).is_some(), "another user's message isn't taken");
    assert!(waiters.offer(from(-100, OWNER)).is_some(), "nor one from another chat");
    waiters.cancel(OWNER, OWNER);
    assert!(other.await.unwrap().is_none());
}

#[tokio::test(start_paused = true)]
async fn a_wait_ends_after_its_timeout() {
    let waiters = Waiters::default();
    assert!(waiters.next(OWNER, OWNER, Duration::from_secs(120)).await.is_none());
    assert!(waiters.lock().is_empty());
}

#[tokio::test]
async fn a_restart_request_reaches_the_receiver() {
    let h = Harness::new("").await;
    let receiver = h.ctx.stop.clone();
    let waiting = tokio::spawn(async move { receiver.restarting().await });
    h.ctx.stop.restart();
    tokio::time::timeout(Duration::from_secs(5), waiting).await.unwrap().unwrap();
}

#[test]
fn every_command_is_in_the_table_with_its_aliases() {
    let names: Vec<&str> = COMMANDS.iter().flat_map(|c| c.names.iter().copied()).collect();
    let unique: HashSet<&str> = names.iter().copied().collect();
    assert_eq!(unique.len(), names.len(), "a name is in the table twice");
    let required = [
        "mirror m",
        "leech l",
        "qbmirror qm",
        "qbleech ql",
        "ytdl y",
        "ytdlleech yl",
        "jdmirror jm",
        "jdleech jl",
        "nzbmirror nm",
        "nzbleech nl",
        "uphoster up",
        "seedrlink slink srlink",
        "clone cl",
        "count",
        "del",
        "list",
        "search",
        "rss",
        "gdclean gdc",
        "status s statusall",
        "cancel c",
        "cancelall call",
        "forcestart fs",
        "stream sl",
        "start",
        "login",
        "help h",
        "ping",
        "log",
        "stats st",
        "memory mem",
        "authorize a",
        "unauthorize ua",
        "addsudo as",
        "rmsudo rs",
        "blacklist bl",
        "rmblacklist rbl",
        "users",
        "broadcast bc",
        "restart r restartall",
        "restartses rses",
        "shell",
        "audit",
        "exportsession",
        "plugins",
        "usetting us",
        "bsetting bs",
        "lockmysession lms",
        crate::commands::ai::ASK,
        "addimage ai",
        "images img",
        "category ctsel",
        "select sel",
        "weblogin",
        "zipmirror zm",
        "unzipmirror uzm",
        "qbzipmirror qzm",
        "qbunzipmirror quzm",
        "ytdlzip yz",
        "zipleech zl",
        "unzipleech uzl",
        "qbzipleech qzl",
        "qbunzipleech quzl",
        "ytdlzipleech yzl",
    ];
    for names in required {
        let names: Vec<&str> = names.split(' ').collect();
        assert!(COMMANDS.iter().any(|c| c.names == names), "{names:?}");
    }
    assert_eq!(COMMANDS.len(), required.len());
}

#[test]
fn every_operation_exists_and_only_start_and_login_are_open() {
    let ops: HashSet<String> = operations().into_iter().map(|o| o.name).collect();
    let used = COMMANDS.iter().map(|c| (c.names[0], c.op)).chain(AREAS.iter().map(|a| (a.name, a.op)));
    for (name, op) in used {
        match op {
            Op::Core(names) => assert!(!names.is_empty() && names.iter().all(|n| ops.contains(*n)), "{name}"),
            Op::Frontend(op) => assert!(ops.contains(op.name()), "{name}"),
            Op::Open => assert!(["start", "login"].contains(&name), "{name} needs no role"),
        }
    }
    let areas: HashSet<&str> = AREAS.iter().map(|a| a.name).collect();
    assert_eq!(areas.len(), AREAS.len());
    assert!(AREAS.iter().all(|a| Data::new(a.name, "x", "").is_ok()));
}
