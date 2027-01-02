//! Tests cancel permissions, status filtering, the cancel-all menus, force-start and multi cancellation.

use std::sync::Arc;

use rmlx_engine::core::CoreError;
use rmlx_types::{ChatRef, TaskId};

use rmlx_types::State;

use super::{cancel, cancel_all, cancel_all_press, force_start};
use crate::client::transport::{Callback, Message, MessageRef, Sent, User};
use crate::dispatch::handler::{Call, CommandFn, HandlerError, Press};
use crate::testing::{Harness, OWNER};
use crate::testing::{harness, submit, submit_queued};
use crate::ui::render::Rendered;

const GROUP: ChatRef = ChatRef { chat: -1_001_000_000_001, thread: None };
const SUDO: i64 = 202;
const USER: i64 = 303;

pub(crate) async fn call(h: &Harness, from: i64, args: &str, reply: Option<i64>) -> Result<(), HandlerError> {
    let actor = h.actor(from).await;
    let mut message = Message::new(MessageRef { chat: GROUP, id: 900 }, format!("/cancel {args}"));
    message.sender = Some(User { id: from, name: "u".into(), username: None, ..User::default() });
    message.reply = reply.map(|id| Box::new(Message::new(MessageRef { chat: GROUP, id }, "/leech x")));
    let tr = h.ctx.tr(actor.user).await;
    cancel(Arc::clone(&h.ctx), Call { actor, role: None, message, name: "cancel", args: args.into(), tr }).await
}

async fn gone(h: &Harness, id: TaskId) {
    while h.ctx.core.task(id).is_some() {
        tokio::task::yield_now().await;
    }
}

#[tokio::test]
async fn the_core_decides_who_may_cancel() {
    let h = harness("").await;
    let owner = h.actor(OWNER).await;
    h.ctx.core.add_sudo(&owner, None, h.actor(SUDO).await.user).await.unwrap();
    h.ctx.core.authorize_user(&owner, None, h.actor(USER).await.user).await.unwrap();
    let owners = submit(&h, owner, GROUP, 1, "magnet:x").await;
    let users = submit(&h, h.actor(USER).await, GROUP, 2, "magnet:x").await;
    let refused = |r: Result<(), HandlerError>| matches!(r, Err(HandlerError::Core(CoreError::Auth(_))));
    assert!(refused(call(&h, USER, &owners.0.to_string(), None).await), "a user can't cancel another's task");
    assert!(refused(call(&h, SUDO, &owners.0.to_string(), None).await), "nor a sudo user the owner's");
    call(&h, SUDO, &users.0.to_string(), None).await.unwrap();
    gone(&h, users).await;
    call(&h, OWNER, "", Some(1)).await.unwrap();
    gone(&h, owners).await;
    assert!(h.fake.take().is_empty(), "a cancel says nothing; the task's notice does");
}

#[tokio::test]
async fn any_user_sees_every_task_and_me_or_an_id_narrows_the_status() {
    let h = harness("").await;
    let owner = h.actor(OWNER).await;
    h.ctx.core.authorize_user(&owner, None, h.actor(USER).await.user).await.unwrap();
    submit(&h, owner, GROUP, 1, "magnet:x").await;
    submit(&h, h.actor(USER).await, GROUP, 2, "magnet:y").await;
    let owner_id = OWNER.to_string();
    for (args, expected) in
        [("", [true, true]), ("me", [false, true]), ("-me", [false, true]), (&*owner_id, [true, false])]
    {
        let shown: String = command(&h, USER, crate::commands::tasks::status::status, "status", args)
            .await
            .iter()
            .filter_map(|s| match s {
                Sent::Send { rendered, .. } => Some(rendered.text()),
                _ => None,
            })
            .collect();
        let names = ["task-1.bin", "task-2.bin"].map(|n| shown.contains(n));
        assert_eq!(names, expected, "/status {args}: {shown}");
    }
}

async fn command(h: &Harness, from: i64, run: CommandFn, name: &'static str, args: &str) -> Vec<Sent> {
    let actor = h.actor(from).await;
    let mut message = Message::new(MessageRef { chat: GROUP, id: 901 }, format!("/{name} {args}"));
    message.sender = Some(User { id: from, name: "u".into(), username: None, ..User::default() });
    h.fake.add_message(message.clone());
    let tr = h.ctx.tr(actor.user).await;
    run(Arc::clone(&h.ctx), Call { actor, role: None, message, name, args: args.into(), tr }).await.unwrap();
    h.fake.take()
}

fn text(sent: &[Sent]) -> Rendered {
    match sent {
        [Sent::Send { rendered, .. }] | [Sent::Edit { rendered, .. }, ..] => rendered.clone(),
        other => panic!("{other:?}"),
    }
}

async fn press(h: &Harness, from: i64, at: MessageRef, data: &str) -> Vec<Sent> {
    let actor = h.actor(from).await;
    let user = User { id: from, name: "u".into(), username: None, ..User::default() };
    let callback = Callback { id: 9, from: user, message: at, data: data.into() };
    let data = h.ctx.menus.press(at.chat.chat, at.id, actor.user, data, h.ctx.clock.now()).unwrap();
    let tr = h.ctx.tr(actor.user).await;
    cancel_all_press(Arc::clone(&h.ctx), Press { actor, role: None, callback, data, tr }).await.unwrap();
    let sent = h.fake.take();
    assert!(matches!(sent.last(), Some(Sent::Answer { alert: false, .. })), "{sent:?}");
    sent
}

#[tokio::test]
async fn cancel_all_menus_and_confirming_cancels_only_that_status() {
    let h = harness("QUEUE_DOWNLOAD = 1").await;
    let owner = h.actor(OWNER).await;
    h.ctx.core.authorize_user(&owner, None, h.actor(USER).await.user).await.unwrap();
    let running = submit(&h, owner, GROUP, 1, "magnet:x").await;
    let queued = submit_queued(&h, owner, GROUP, 2, "magnet:x").await;
    let users = submit_queued(&h, h.actor(USER).await, GROUP, 3, "magnet:x").await;

    let sent = command(&h, OWNER, cancel_all, "cancelall", "").await;
    let [Sent::Send { at, rendered, .. }] = &sent[..] else { panic!() };
    insta::assert_snapshot!("cancelall_menu", rendered);
    insta::assert_snapshot!("cancelall_menu_all", text(&press(&h, OWNER, *at, "cancelall:bot:a").await));
    press(&h, OWNER, *at, "cancelall:user:m").await;
    insta::assert_snapshot!("cancelall_confirm", text(&press(&h, OWNER, *at, "cancelall:ms:QD:m").await));
    press(&h, OWNER, *at, "cancelall:yes:QD:m").await;
    while h.ctx.core.task(queued).is_some() {
        tokio::task::yield_now().await;
    }
    assert!(h.ctx.core.task(running).is_some(), "only the queued task is cancelled");
    assert!(h.ctx.core.task(users).is_some(), "and only the caller's");

    let sent = command(&h, USER, cancel_all, "cancelall", "").await;
    insta::assert_snapshot!("cancelall_menu_user", text(&sent));
    let [Sent::Send { at, .. }] = &sent[..] else { panic!() };
    let forged = h.ctx.menus.press(at.chat.chat, at.id, owner.user, "cancelall:close", h.ctx.clock.now());
    assert!(forged.is_err(), "the menu is its caller's");
    let sent = press(&h, USER, *at, "cancelall:close").await;
    assert!(sent.iter().filter(|s| matches!(s, Sent::Delete(_))).count() == 2, "{sent:?}");
}

#[tokio::test]
async fn force_start_fu_starts_only_the_upload() {
    let h = harness("QUEUE_UPLOAD = 1").await;
    let owner = h.actor(OWNER).await;
    let uploading = submit(&h, owner, GROUP, 1, "magnet:done").await;
    let waiting = submit(&h, owner, GROUP, 2, "magnet:done").await;
    for (id, state) in [(uploading, State::Uploading), (waiting, State::QueuedUpload)] {
        while h.ctx.core.task(id).is_none_or(|t| t.state != state) {
            tokio::task::yield_now().await;
        }
    }
    let fd = command(&h, OWNER, force_start, "forcestart", &format!("fd {}", waiting.0)).await;
    assert_eq!(text(&fd).text(), "This task isn't waiting to download.");
    let fu = command(&h, OWNER, force_start, "forcestart", &format!("fu {}", waiting.0)).await;
    assert_eq!(text(&fu).text(), "The upload starts now.");
    while h.ctx.core.task(waiting).is_none_or(|t| t.state != State::Uploading) {
        tokio::task::yield_now().await;
    }
    let none = command(&h, OWNER, force_start, "forcestart", "9").await;
    assert_eq!(text(&none).text(), "There is no task 9\nSee /status for the tasks and their numbers.");
    let usage = command(&h, OWNER, force_start, "forcestart", "").await;
    insta::assert_snapshot!("forcestart_usage", text(&usage));
}

#[tokio::test]
async fn only_its_owner_or_sudo_stops_a_multi() {
    const OTHER: i64 = 304;
    let h = harness("").await;
    let owner = h.actor(OWNER).await;
    let user = h.actor(USER).await.user;
    h.ctx.core.add_sudo(&owner, None, h.actor(SUDO).await.user).await.unwrap();
    h.ctx.core.authorize_user(&owner, None, user).await.unwrap();
    h.ctx.core.authorize_user(&owner, None, h.actor(OTHER).await.user).await.unwrap();
    for (from, said) in [(OTHER, "Only the person"), (SUDO, "The rest of these"), (USER, "The rest of these")] {
        h.ctx.multi.lock().unwrap().insert("a1b2c3".into(), user);
        call(&h, from, "a1b2c3", None).await.unwrap();
        assert!(text(&h.fake.take()).text().starts_with(said), "{from}");
        assert_eq!(h.ctx.multi.lock().unwrap().is_empty(), from != OTHER, "{from}");
    }
}

#[tokio::test]
async fn a_multi_tag_stops_the_multi_and_unknown_ids_are_named() {
    let h = harness("").await;
    let owner = h.actor(OWNER).await.user;
    h.ctx.multi.lock().unwrap().insert("a1b2c3".into(), owner);
    assert!(matches!(call(&h, 555, "a1b2c3", None).await, Err(HandlerError::Core(_))));
    assert!(h.ctx.multi.lock().unwrap().contains_key("a1b2c3"), "no role, no stop");
    call(&h, OWNER, "a1b2c3", None).await.unwrap();
    assert!(h.ctx.multi.lock().unwrap().is_empty());
    assert_eq!(text(&h.fake.take()).text(), "The rest of these tasks won't start.");

    call(&h, OWNER, "77", None).await.unwrap();
    call(&h, OWNER, "", Some(5)).await.unwrap();
    call(&h, OWNER, "", None).await.unwrap();
    let texts: Vec<String> = h
        .fake
        .take()
        .into_iter()
        .map(|s| match s {
            Sent::Send { rendered, .. } => rendered.to_string(),
            other => panic!("{other:?}"),
        })
        .collect();
    insta::assert_snapshot!("cancel_replies", texts.join("\n"));
}
