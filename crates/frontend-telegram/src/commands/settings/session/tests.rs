//! Tests that a session is set only in PM and that `/lockmysession` locks it.

use std::sync::Arc;
use std::time::Duration;

use rmlx_types::ChatRef;

use super::{lock_session, set, status};
use crate::client::transport::{Message, MessageRef, Sent};
use crate::dispatch::callback::Menu;
use crate::testing::{CHAT, Harness, OWNER, call, press, user};

const PM: ChatRef = ChatRef { chat: OWNER, thread: None };

fn menu(h: &Harness, at: MessageRef) {
    let expires = h.ctx.clock.now() + Duration::from_secs(60);
    h.ctx.menus.open(at.chat.chat, at.id, Menu { area: "userset", owner: None, expires });
}

async fn reply(h: &Harness, id: i64, text: &str) {
    let mut message = Message::new(MessageRef { chat: PM, id }, text);
    message.sender = Some(user(OWNER));
    while let Some(back) = h.ctx.waiters.offer(message) {
        message = back;
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

fn texts(sent: &[Sent]) -> Vec<String> {
    sent.iter()
        .filter_map(|s| match s {
            Sent::Send { rendered, .. } | Sent::Answer { rendered, .. } => Some(rendered.text()),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn a_session_is_set_only_in_pm_and_lockmysession_locks_it() {
    let h = Harness::new("").await;
    let owner = h.actor(OWNER).await;
    let tr = h.ctx.tr(owner.user).await;
    let group = MessageRef { chat: CHAT, id: 50 };
    menu(&h, group);
    assert!(!set(&h.ctx, &press(&h, OWNER, group, "userset:sesset").await.unwrap(), CHAT).await.unwrap());
    assert_eq!(texts(&h.fake.take()), ["Open a private chat with the bot to set your session."]);

    let private = MessageRef { chat: PM, id: 60 };
    menu(&h, private);
    let pressed = press(&h, OWNER, private, "userset:sesset").await.unwrap();
    let setting = tokio::spawn({
        let ctx = Arc::clone(&h.ctx);
        async move { set(&ctx, &pressed, PM).await }
    });
    reply(&h, 61, "correct horse battery").await;
    reply(&h, 62, &format!("  {}  ", "1BV".repeat(100))).await;
    assert!(setting.await.unwrap().unwrap());
    assert!(texts(&h.fake.take()).iter().any(|t| t.starts_with("⧉ Session saved\n")));
    let (state, lock_now) = status(&h.ctx, &tr, owner.user, true);
    assert!(lock_now && state.starts_with("Open, "), "{state}");

    lock_session(Arc::clone(&h.ctx), call(&h, OWNER, "lockmysession", "").await).await.unwrap();
    let purged = "⧉ Session locked\nThe bot forgot the key to your Telegram session. Running tasks will still finish.";
    assert_eq!(texts(&h.fake.take()), [purged]);
    assert_eq!(status(&h.ctx, &tr, owner.user, true), ("Locked".into(), false));
}
