//! Tests live status edits, shared renders, resending, deletion, topics and banner captions.

use std::sync::Arc;
use std::sync::atomic::Ordering::SeqCst;
use std::time::Duration;

use rmlx_types::{ChatRef, Event, OptionValue, TaskId};
use tokio::sync::broadcast;
use tokio_util::sync::CancellationToken;

use super::{Key, Live, Scope};
use crate::client::transport::{Sent, TransportError};
use crate::testing::{Harness, OWNER, flat};
use crate::testing::{harness, submit};

const GROUP: ChatRef = ChatRef { chat: -1_001_000_000_001, thread: None };
const OTHER: ChatRef = ChatRef { chat: -1_001_000_000_002, thread: None };

async fn opened(h: &Harness, live: &Live, chat: ChatRef) {
    let owner = h.actor(OWNER).await;
    assert!(live.open(&h.ctx, Key::Chat(chat.chat), chat, None, owner, Scope::All).await.unwrap());
}

async fn settle() {
    for _ in 0..300 {
        tokio::task::yield_now().await;
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn edits(h: &Harness) -> usize {
    h.fake.take().iter().filter(|s| matches!(s, Sent::Edit { .. })).count()
}

#[tokio::test(start_paused = true)]
async fn ten_changes_in_one_interval_give_one_edit_and_the_same_text_gives_none() {
    let h = harness("STATUS_UPDATE_INTERVAL = 10").await;
    let owner = h.actor(OWNER).await;
    let id = submit(&h, owner, GROUP, 1, "magnet:x").await;
    let live = Arc::new(Live::default());
    opened(&h, &live, GROUP).await;
    h.fake.take();
    let (tx, rx) = broadcast::channel(64);
    let stop = CancellationToken::new();
    let running = tokio::spawn({
        let (live, ctx, stop) = (Arc::clone(&live), Arc::clone(&h.ctx), stop.clone());
        async move { live.run(&ctx, rx, &stop).await }
    });
    h.clock.advance(Duration::from_secs(1));
    for _ in 0..10 {
        tx.send(Arc::new(Event::TaskChanged(id))).unwrap();
    }
    settle().await;
    assert_eq!(edits(&h), 0, "not before the interval");
    tokio::time::advance(Duration::from_secs(10)).await;
    settle().await;
    assert_eq!(edits(&h), 1);
    h.clock.advance(Duration::from_secs(1));
    tokio::time::advance(Duration::from_secs(10)).await;
    settle().await;
    assert_eq!(edits(&h), 1, "with no event, the elapsed time still moves");
    tokio::time::advance(Duration::from_secs(10)).await;
    settle().await;
    assert_eq!(edits(&h), 0, "no change in the rendered text, no edit");
    stop.cancel();
    running.await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn a_new_tasks_name_is_shown_within_seconds_under_the_users_own_name() {
    let h = harness("STATUS_UPDATE_INTERVAL = 60").await;
    let owner = h.actor(OWNER).await;
    h.ctx.meet(&crate::client::transport::User { name: "Ada".into(), ..crate::testing::user(OWNER) });
    let id = submit(&h, owner, GROUP, 1, "magnet:x").await;
    let live = Arc::new(Live::default());
    let (tx, rx) = broadcast::channel(64);
    let stop = CancellationToken::new();
    let running = tokio::spawn({
        let (live, ctx, stop) = (Arc::clone(&live), Arc::clone(&h.ctx), stop.clone());
        async move { live.run(&ctx, rx, &stop).await }
    });
    tx.send(Arc::new(Event::TaskAdded(id))).unwrap();
    settle().await;
    let sends = h.fake.take();
    let shown =
        sends.iter().find_map(|s| if let Sent::Send { rendered, .. } = s { Some(rendered.text()) } else { None });
    assert!(shown.is_some_and(|text| flat(&text).contains("User Ada")), "{sends:?}");
    h.clock.advance(Duration::from_secs(5));
    tx.send(Arc::new(Event::TaskChanged(id))).unwrap();
    settle().await;
    tokio::time::advance(Duration::from_secs(5)).await;
    settle().await;
    assert_eq!(edits(&h), 1, "well before the minute is over");
    stop.cancel();
    running.await.unwrap();
}

#[tokio::test]
async fn chats_on_the_same_page_share_one_render() {
    let h = harness("").await;
    submit(&h, h.actor(OWNER).await, GROUP, 1, "magnet:x").await;
    let live = Live::default();
    opened(&h, &live, GROUP).await;
    opened(&h, &live, OTHER).await;
    h.fake.take();
    live.renders.store(0, SeqCst);
    h.clock.advance(Duration::from_secs(1));
    live.refresh(&h.ctx).await;
    assert_eq!((live.renders.load(SeqCst), edits(&h)), (1, 2));

    h.fake.fail(OTHER.chat, TransportError::Gone);
    h.clock.advance(Duration::from_secs(1));
    live.refresh(&h.ctx).await;
    assert!(!live.lock().contains_key(&Key::Chat(OTHER.chat)), "a 40x answer drops the status");
}

#[tokio::test]
async fn a_status_is_resent_at_the_bottom_and_deleted_when_no_task_is_left() {
    let h = harness("").await;
    let owner = h.actor(OWNER).await;
    let id = submit(&h, owner, GROUP, 1, "magnet:x").await;
    let live = Live::default();
    opened(&h, &live, GROUP).await;
    let [Sent::Send { at: first, .. }] = &h.fake.take()[..] else { panic!() };
    opened(&h, &live, GROUP).await;
    let [Sent::Send { at: second, .. }, Sent::Delete(deleted)] = &h.fake.take()[..] else { panic!() };
    assert_eq!(deleted, first);
    h.ctx.core.cancel(&owner, Some(GROUP), id).await.unwrap();
    while h.ctx.core.task(id).is_some() {
        tokio::task::yield_now().await;
    }
    live.refresh(&h.ctx).await;
    assert!(live.lock().is_empty());
    assert_eq!(h.fake.take(), [Sent::Delete(*second)], "the finished status goes");
}

#[tokio::test]
async fn a_status_left_on_a_filter_is_deleted_too_when_no_task_is_left() {
    let h = harness("").await;
    let owner = h.actor(OWNER).await;
    let id = submit(&h, owner, GROUP, 1, "magnet:x").await;
    let live = Live::default();
    opened(&h, &live, GROUP).await;
    let [Sent::Send { at, .. }] = &h.fake.take()[..] else { panic!() };
    assert!(live.press(&h.ctx, *at, "st", "UP").await.unwrap());
    assert!(matches!(&h.fake.take()[..], [Sent::Edit { .. }]), "other tasks run: the filter shows none");
    h.ctx.core.cancel(&owner, Some(GROUP), id).await.unwrap();
    while h.ctx.core.task(id).is_some() {
        tokio::task::yield_now().await;
    }
    live.refresh(&h.ctx).await;
    assert_eq!(h.fake.take(), [Sent::Delete(*at)]);
}

#[tokio::test]
async fn tasks_info_stays_open_until_back() {
    let h = harness("").await;
    let owner = h.actor(OWNER).await;
    submit(&h, owner, GROUP, 1, "magnet:x").await;
    let live = Live::default();
    opened(&h, &live, GROUP).await;
    let [Sent::Send { at, .. }] = &h.fake.take()[..] else { panic!("the status is sent") };
    let shown = || live.lock().values().next().unwrap().shown.to_string().contains(r#"action: "x""#);
    assert!(live.press(&h.ctx, *at, "ov", "").await.unwrap());
    live.refresh(&h.ctx).await;
    assert!(!shown(), "an update keeps the page that was chosen");
    assert!(live.press(&h.ctx, *at, "ref", "").await.unwrap());
    assert!(shown());
}

#[tokio::test(start_paused = true)]
async fn a_task_added_from_a_topic_opens_the_status_in_that_topic() {
    let h = harness("").await;
    let live = Arc::new(Live::default());
    let stop = CancellationToken::new();
    let running = tokio::spawn({
        let (live, ctx, stop) = (Arc::clone(&live), Arc::clone(&h.ctx), stop.clone());
        let events = ctx.core.events();
        async move { live.run(&ctx, events, &stop).await }
    });
    let topic = ChatRef { chat: GROUP.chat, thread: Some(7) };
    let id: TaskId = submit(&h, h.actor(OWNER).await, topic, 5, "magnet:x").await;
    let sent = loop {
        if let Some(sent) = h.fake.take().into_iter().find(|s| matches!(s, Sent::Send { .. })) {
            break sent;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    };
    let Sent::Send { at, reply_to, rendered } = sent else { panic!() };
    assert_eq!((at.chat, reply_to), (topic, Some(5)));
    assert!(rendered.to_string().contains(&format!(r#"action: "x", args: "{}""#, id.0)));
    stop.cancel();
    running.await.unwrap();
}

#[tokio::test]
async fn a_status_sent_as_a_photo_keeps_its_caption_edits_when_images_are_turned_off() {
    let h = harness("USE_IMAGES = true\nIMAGES = [\"https://a.example/1.jpg\"]").await;
    let owner = h.actor(OWNER).await;
    submit(&h, owner, GROUP, 1, "magnet:x").await;
    let live = Live::default();
    opened(&h, &live, GROUP).await;
    let [Sent::Send { rendered, .. }] = &h.fake.take()[..] else { panic!("the status is sent") };
    assert!(rendered.media().is_some(), "the status goes out under a banner");

    h.ctx.config.set("USE_IMAGES", Some(OptionValue::Bool(false))).await.unwrap();
    for message in [2, 3, 4] {
        submit(&h, owner, GROUP, message, "magnet:x").await;
    }
    live.refresh(&h.ctx).await;
    let [Sent::Edit { rendered, .. }] = &h.fake.take()[..] else { panic!("the photo status is still edited") };
    assert_eq!(rendered.to_string().matches(r#"action: "x""#).count(), 2, "the page still holds at most 2 tasks");
}

#[tokio::test(start_paused = true)]
async fn two_submits_leave_one_status_replying_to_the_second() {
    let h = harness("").await;
    let live = Arc::new(Live::default());
    let stop = CancellationToken::new();
    let running = tokio::spawn({
        let (live, ctx, stop) = (Arc::clone(&live), Arc::clone(&h.ctx), stop.clone());
        let events = ctx.core.events();
        async move { live.run(&ctx, events, &stop).await }
    });
    let owner = h.actor(OWNER).await;
    let mut sent = Vec::new();
    for message in [1, 2] {
        submit(&h, owner, GROUP, message, "magnet:x").await;
        while !sent.iter().any(|s| matches!(s, Sent::Send { reply_to: Some(m), .. } if *m == message)) {
            tokio::time::sleep(Duration::from_millis(10)).await;
            sent.extend(h.fake.take().into_iter().filter(|s| !matches!(s, Sent::Edit { .. })));
        }
    }
    let [
        Sent::Send { at: first, reply_to: Some(1), .. },
        Sent::Send { at: second, reply_to: Some(2), .. },
        Sent::Delete(deleted),
    ] = &sent[..]
    else {
        panic!("{sent:?}")
    };
    assert_eq!(deleted, first);
    assert_eq!(live.lock()[&Key::Chat(GROUP.chat)].at, *second);
    stop.cancel();
    running.await.unwrap();
}
