//! Tests that a feed item starts the subscriber's task, only posts a note without a command, and needs a role;
//! an item Telegram makes wait comes later without holding up the next one; a user
//! without a username is named, not shown as HTML.

use std::sync::Arc;
use std::time::Duration;

use rmlx_types::{ChatRef, Event, Origin};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use super::{Item, item, run};
use crate::client::transport::{Sent, TransportError};
use crate::dispatch::router::Router;
use crate::testing::{OWNER, harness};

const RSS: ChatRef = ChatRef { chat: -100_500, thread: None };

fn it(user: rmlx_types::UserId, command: Option<&str>) -> Item {
    Item {
        feed: "The Feed".into(),
        user,
        command: command.map(str::to_owned),
        tag: None,
        title: String::new(),
        link: "https://x.test/a.bin".into(),
        size: 0,
    }
}

async fn start(h: &crate::testing::Harness, it: &Item) -> Option<JoinHandle<()>> {
    item(&h.ctx, &Router::new(), it).await
}

#[tokio::test]
async fn an_items_command_is_posted_and_starts_the_subscribers_task() {
    let h = harness("RSS_CHAT = \"-100500\"").await;
    let user = h.ctx.core.identify(OWNER).await.unwrap();
    let it = Item { command: Some("mirror -up gd".into()), ..it(user, None) };
    start(&h, &it).await.unwrap().await.unwrap();
    let sent = h.fake.take();
    let [Sent::Send { at, rendered, .. }] = &sent[..] else { panic!("{sent:?}") };
    assert_eq!((at.chat, rendered.text().as_str()), (RSS, "/mirror https://x.test/a.bin -up gd"));
    let owner = h.actor(OWNER).await;
    let tasks = h.ctx.core.list(&owner, None, true).await.unwrap();
    let [task] = &tasks[..] else { panic!("{tasks:?}") };
    assert_eq!(task.owner, user);
    assert_eq!(task.origin, Origin::Rss { title: "The Feed".into(), chat: Some(RSS), message: at.id });
}

#[tokio::test]
async fn an_item_without_a_command_posts_the_note_and_starts_no_task() {
    let h = harness("RSS_CHAT = \"-100500\"").await;
    let user = h.ctx.core.identify(OWNER).await.unwrap();
    let it = Item {
        command: None,
        tag: Some("tag & <the> user".into()),
        title: "A <big> file".into(),
        link: "https://x.test/a.bin?x=1&y=2".into(),
        size: 2048,
        ..it(user, None)
    };
    assert!(start(&h, &it).await.is_none());
    let sent = h.fake.take();
    let [Sent::Send { at, rendered, .. }] = &sent[..] else { panic!("{sent:?}") };
    assert_eq!(at.chat, RSS);
    assert_eq!(
        rendered.text(),
        "⧉ The Feed ⟩ 2 KB\nA <big> file\nhttps://x.test/a.bin?x=1&y=2\nFor\u{a0} tag & <the> user  ·  101"
    );
    let owner = h.actor(OWNER).await;
    assert!(h.ctx.core.list(&owner, None, true).await.unwrap().is_empty());
}

#[tokio::test]
async fn a_subscriber_without_a_role_gets_no_task() {
    let h = harness("RSS_CHAT = \"-100500\"").await;
    let user = h.ctx.core.identify(777).await.unwrap();
    let it = Item { command: Some("mirror -up gd".into()), ..it(user, None) };
    start(&h, &it).await.unwrap().await.unwrap();
    let owner = h.actor(OWNER).await;
    assert!(h.ctx.core.list(&owner, None, true).await.unwrap().is_empty());
}

#[tokio::test]
async fn an_item_telegram_makes_wait_comes_later_and_the_next_one_at_once() {
    let h = harness("RSS_CHAT = \"-100500\"").await;
    let user = h.ctx.core.identify(OWNER).await.unwrap();
    let (events, stop) = (tokio::sync::broadcast::channel(8).0, CancellationToken::new());
    let running = tokio::spawn({
        let (ctx, events, stop) = (Arc::clone(&h.ctx), events.subscribe(), stop.clone());
        async move { run(&ctx, &Arc::new(Router::new()), events, &stop).await }
    });
    h.fake.fail_next(RSS.chat, TransportError::Flood(Duration::from_millis(300)));
    for title in ["first", "second"] {
        events
            .send(Arc::new(Event::RssItem {
                feed: "The Feed".into(),
                user,
                command: None,
                tag: None,
                title: title.into(),
                link: "https://x.test/a.bin".into(),
                size: 0,
            }))
            .unwrap();
    }
    let mut names = Vec::new();
    let all = async {
        while names.len() < 2 {
            for sent in h.fake.take() {
                let Sent::Send { rendered, .. } = sent else { continue };
                names.extend(["first", "second"].into_iter().filter(|name| rendered.text().contains(name)));
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(5), all).await.expect("both items are posted");
    assert_eq!(names, ["second", "first"]);
    stop.cancel();
    running.await.unwrap();
}

#[tokio::test]
async fn a_subscriber_without_a_username_is_named_in_the_note_and_the_task() {
    let h = harness("RSS_CHAT = \"-100500\"").await;
    let user = h.ctx.core.identify(OWNER).await.unwrap();
    let it = Item { tag: Some("<a href=\"tg://user?id=101\">Tom &amp; Jo</a>".into()), ..it(user, None) };
    start(&h, &it).await;
    let sent = h.fake.take();
    let [Sent::Send { rendered, .. }] = &sent[..] else { panic!("{sent:?}") };
    assert!(rendered.text().ends_with("Tom & Jo  ·  101"), "{}", rendered.text());
    assert_eq!(super::name(it.tag.as_deref().unwrap()), "Tom & Jo");
}
