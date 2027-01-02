//! Tests of the `/rss` menu, subscribe, get, edit, pause, pages and that users can't touch others' feeds.

use std::sync::Arc;
use std::time::Duration;

use rmlx_engine::core::rss::ops::Listing;

use super::{rss, rss_press};
use crate::client::transport::{Message, MessageRef, Sent};
use crate::testing::{CHAT, FakeFeeds, Harness, OWNER, call, press, run, sent, user};
use crate::ui::render::{Action, Media, Rendered};

const USER: i64 = 7;
const LINK: &str = "https://feeds.test/a";
const SAID: i64 = 80;

fn body(items: usize) -> String {
    let entries: String = (1..=items)
        .map(|n| {
            let size = if n == 1 { "<size>2147483648</size>" } else { "" };
            format!("<item><title>Item {n}</title><link>{LINK}/{n}</link>{size}</item>")
        })
        .collect();
    format!("<?xml version=\"1.0\"?><rss version=\"2.0\"><channel><title>Fixture Feed</title>{entries}</channel></rss>")
}

fn long() -> String {
    let title = "a long torrent title with plenty of padding to pass the four thousand byte inline limit";
    let entries: String =
        (1..=100).map(|n| format!("<item><title>{title} {n}</title><link>{LINK}/long/{n}</link></item>")).collect();
    format!("<?xml version=\"1.0\"?><rss version=\"2.0\"><channel><title>Fixture Feed</title>{entries}</channel></rss>")
}

async fn setup(config: &str) -> (Harness, Arc<FakeFeeds>) {
    let feeds = Arc::new(FakeFeeds::default());
    feeds.set(LINK, &body(3));
    let h = Harness::with_feeds(config, Arc::clone(&feeds)).await;
    let owner = h.actor(OWNER).await;
    h.ctx.core.authorize_user(&owner, None, h.actor(USER).await.user).await.unwrap();
    (h, feeds)
}

async fn open(h: &Harness, from: i64) -> MessageRef {
    rss(Arc::clone(&h.ctx), call(h, from, "rss", "").await).await.unwrap();
    let [first] = &h.fake.take()[..] else { panic!() };
    *sent(first).0
}

async fn say(h: &Harness, from: i64, text: &str) {
    let mut message = Message::new(MessageRef { chat: CHAT, id: SAID }, text);
    message.sender = Some(user(from));
    while let Some(back) = h.ctx.waiters.offer(message.clone()) {
        message = back;
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

async fn press_say(h: &Harness, from: i64, at: MessageRef, data: &str, text: &str) -> Vec<Sent> {
    let task = tokio::spawn(rss_press(Arc::clone(&h.ctx), press(h, from, at, data).await.unwrap()));
    say(h, from, text).await;
    task.await.unwrap().unwrap();
    h.fake.take()
}

fn said(done: &[Sent]) -> Option<MessageRef> {
    done.iter().find_map(|sent| match sent {
        Sent::Send { at, reply_to: Some(id), .. } if *id == SAID => Some(*at),
        _ => None,
    })
}

fn answer(done: &[Sent]) -> Option<&Rendered> {
    done.iter().find_map(|sent| match sent {
        Sent::Send { reply_to: Some(id), rendered, .. } if *id == SAID => Some(rendered),
        _ => None,
    })
}

fn edited_to(done: &[Sent]) -> Option<&Rendered> {
    let at = said(done)?;
    done.iter().find_map(|sent| match sent {
        Sent::Edit { message, rendered } if *message == at => Some(rendered),
        _ => None,
    })
}

#[tokio::test]
async fn the_menu_for_a_plain_user_and_the_sudo_with_and_without_rss_chat() {
    let (h, _) = setup("").await;
    rss(Arc::clone(&h.ctx), call(&h, USER, "rss", "").await).await.unwrap();
    let [first] = &h.fake.take()[..] else { panic!() };
    insta::assert_snapshot!("rss_menu_user", sent(first).1);
    rss(Arc::clone(&h.ctx), call(&h, OWNER, "rss", "").await).await.unwrap();
    let [first] = &h.fake.take()[..] else { panic!() };
    insta::assert_snapshot!("rss_menu_sudo", sent(first).1);
    let at = *sent(first).0;
    run(&h.ctx, rss_press, press(&h, OWNER, at, "rss:admin:101").await.unwrap()).await;
    let [Sent::Answer { .. }, Sent::Edit { rendered, .. }] = &h.fake.take()[..] else { panic!() };
    insta::assert_snapshot!("rss_admin", rendered);
    let at = open(&h, USER).await;
    run(&h.ctx, rss_press, press(&h, USER, at, "rss:admin:7").await.unwrap()).await;
    let [Sent::Answer { .. }, Sent::Edit { rendered, .. }] = &h.fake.take()[..] else { panic!() };
    assert!(!rendered.to_string().contains("allunsub"), "only a sudo sees everyone's feeds: {rendered}");
    let (h, _) = setup("RSS_CHAT = \"-100\"").await;
    rss(Arc::clone(&h.ctx), call(&h, OWNER, "rss", "").await).await.unwrap();
    let [first] = &h.fake.take()[..] else { panic!() };
    insta::assert_snapshot!("rss_menu_sudo_chat", sent(first).1);
}

#[tokio::test]
async fn a_subscription_is_answered_with_the_card_and_listed() {
    let (h, _) = setup("").await;
    let at = open(&h, USER).await;
    let line = "Title https://feeds.test/a -c mirror -inf 1080 or 720 -stv true";
    let done = press_say(&h, USER, at, "rss:sub:7", line).await;
    let Some(card) = answer(&done) else { panic!("{done:?}") };
    insta::assert_snapshot!("rss_subscribed", card);
    let Some(Sent::Edit { rendered: help, .. }) = done.iter().find(|s| matches!(s, Sent::Edit { .. })) else {
        panic!()
    };
    insta::assert_snapshot!("rss_prompt_sub", help);
    run(&h.ctx, rss_press, press(&h, USER, at, "rss:list:7:0").await.unwrap()).await;
    let [Sent::Answer { .. }, Sent::Edit { rendered, .. }] = &h.fake.take()[..] else { panic!() };
    insta::assert_snapshot!("rss_list", rendered);
}

#[tokio::test]
async fn get_returns_the_last_items_until_the_depth_or_a_document() {
    let (h, feeds) = setup("").await;
    let at = open(&h, USER).await;
    press_say(&h, USER, at, "rss:sub:7", "Title https://feeds.test/a").await;

    let done = press_say(&h, USER, at, "rss:get:7", "Title 3").await;
    let items = (1..=3).map(|n| format!("\n\nItem {n}\n{LINK}/{n}")).collect::<String>();
    assert_eq!(edited_to(&done).map(Rendered::text), Some(format!("⧉ Latest posts ⟩ Title{items}")));

    let done = press_say(&h, USER, at, "rss:get:7", "Title 200").await;
    assert_eq!(
        edited_to(&done).map(Rendered::text).as_deref(),
        Some("⧉ The posts could not be read\nThe feed doesn't hold that many posts. Ask for fewer.")
    );

    feeds.set(LINK, &long());
    let done = press_say(&h, USER, at, "rss:get:7", "Title 100").await;
    let title = "a long torrent title with plenty of padding to pass the four thousand byte inline limit";
    let file = (1..=100).map(|n| format!("\n\n{title} {n}\n{LINK}/long/{n}")).collect::<String>();
    let Some((name, data)) = done.iter().find_map(|sent| match sent {
        Sent::Send { rendered, .. } => match rendered.media() {
            Some(Media::Document { name, data }) => Some((name.clone(), data.clone())),
            _ => None,
        },
        _ => None,
    }) else {
        panic!("{done:?}")
    };
    assert_eq!(name, "Title 100.txt");
    assert_eq!(String::from_utf8_lossy(&data), format!("⧉ Latest posts ⟩ Title{file}"));
    assert!(done.iter().any(|sent| matches!(sent, Sent::Delete(at) if Some(*at) == said(&done))));
}

#[tokio::test]
async fn an_edit_clears_only_what_it_names() {
    let (h, _) = setup("").await;
    let at = open(&h, USER).await;
    let line = "Title https://feeds.test/a -c mirror -inf 1080 or 720 -exf hevc -stv true";
    press_say(&h, USER, at, "rss:sub:7", line).await;
    let done = press_say(&h, USER, at, "rss:edit:7", "Title -c none -inf none").await;
    assert!(done.iter().all(|sent| !matches!(sent, Sent::Send { .. })), "no confirmation ({done:?})");
    let user = h.actor(USER).await;
    let Listing { feeds, .. } = h.ctx.core.rss_list(&user, Some(CHAT), false, 0).await.unwrap();
    let [feed] = &feeds[..] else { panic!("{feeds:?}") };
    assert!(feed.command.is_none(), "the command was cleared");
    assert!(feed.include.is_empty(), "the include list was cleared");
    assert_eq!(feed.exclude, [vec!["hevc".to_owned()]], "the rest stays as it is");
    assert!(feed.sensitive, "the rest stays as it is");
}

#[tokio::test]
async fn a_plain_user_pressing_another_users_menu_is_refused() {
    let (h, _) = setup("").await;
    let at = open(&h, OWNER).await;
    run(&h.ctx, rss_press, press(&h, USER, at, "rss:sub:101").await.unwrap()).await;
    let done = h.fake.take();
    let [Sent::Answer { rendered, alert: true, .. }] = &done[..] else { panic!("{done:?}") };
    assert_eq!(rendered.text(), "This menu belongs to someone else. Send /rss to open your own.");
}

async fn feed_of(h: &Harness, title: &str) -> Option<rmlx_store::RssFeed> {
    let all = h.ctx.core.rss_list(&h.actor(OWNER).await, Some(CHAT), true, 0).await.unwrap();
    all.feeds.into_iter().find(|feed| feed.title == title)
}

#[tokio::test]
async fn a_user_cannot_pause_another_users_feed_but_a_sudo_can() {
    let (h, _) = setup("").await;
    let (theirs, mine) = (open(&h, USER).await, open(&h, OWNER).await);
    press_say(&h, USER, theirs, "rss:sub:7", "Title https://feeds.test/a").await;
    press_say(&h, OWNER, mine, "rss:sub:101", "Other https://feeds.test/a").await;
    let done = press_say(&h, USER, theirs, "rss:pause:7", "Other").await;
    assert!(done.iter().any(
        |sent| matches!(sent, Sent::Send { rendered, .. } if rendered.text() == "⧉ There is no feed named Other")
    ));
    assert!(!feed_of(&h, "Other").await.unwrap().paused, "the owner's feed stays running");
    let done = press_say(&h, OWNER, mine, "rss:unsubscribe:101", "None").await;
    let Some(Sent::Edit { rendered, .. }) = done.iter().find(|s| matches!(s, Sent::Edit { .. })) else { panic!() };
    insta::assert_snapshot!("rss_prompt_unsubscribe", rendered);
    press_say(&h, OWNER, mine, "rss:pause:101", "Title").await;
    assert!(feed_of(&h, "Title").await.unwrap().paused, "a sudo pauses any user's feed");
}

#[tokio::test]
async fn use_this_chat_stores_the_topic_and_a_plain_user_cannot_unsubscribe_everyone() {
    let (h, _) = setup("").await;
    let (theirs, mine) = (open(&h, USER).await, open(&h, OWNER).await);
    run(&h.ctx, rss_press, press(&h, OWNER, mine, "rss:setchat:101").await.unwrap()).await;
    let done = h.fake.take();
    let Some(Sent::Answer { rendered, alert: true, .. }) = done.first() else { panic!("{done:?}") };
    assert_eq!(rendered.text(), "New posts now go to -100|7");
    let stored = rmlx_engine::core::rss::target(&*h.ctx.config);
    assert!(matches!(stored, Some(rmlx_engine::core::rss::Target::Id(at)) if at == CHAT), "{stored:?}");
    press_say(&h, USER, theirs, "rss:sub:7", "Title https://feeds.test/a").await;
    for forged in ["rss:allunsub:7", "rss:allunsubyes:7"] {
        let refused = rss_press(Arc::clone(&h.ctx), press(&h, USER, theirs, forged).await.unwrap()).await;
        assert!(refused.is_err(), "the all-users buttons need sudo");
    }
    h.fake.take();
    assert!(feed_of(&h, "Title").await.is_some(), "a plain user can't unsubscribe everyone");
}

#[tokio::test]
async fn removing_feeds_says_what_happened_and_everyones_only_after_a_question() {
    let (h, _) = setup("").await;
    let (theirs, mine) = (open(&h, USER).await, open(&h, OWNER).await);
    press_say(&h, USER, theirs, "rss:sub:7", "Title https://feeds.test/a").await;
    let done = press_say(&h, OWNER, mine, "rss:deluser:101", "7 999 abc").await;
    let told = answer(&done).map(Rendered::text);
    assert_eq!(told.as_deref(), Some("⧉ Feeds removed: 1\nNo feeds found for 999, abc"));

    press_say(&h, USER, theirs, "rss:sub:7", "Title https://feeds.test/a").await;
    run(&h.ctx, rss_press, press(&h, OWNER, mine, "rss:allunsub:101").await.unwrap()).await;
    let [Sent::Answer { .. }, Sent::Edit { rendered, .. }] = &h.fake.take()[..] else { panic!() };
    assert!(rendered.to_string().contains("rss:allunsubyes:101"), "{rendered}");
    assert!(feed_of(&h, "Title").await.is_some(), "nothing is removed before the answer");
    run(&h.ctx, rss_press, press(&h, OWNER, mine, "rss:allunsubyes:101").await.unwrap()).await;
    let [Sent::Answer { rendered, .. }, Sent::Edit { .. }] = &h.fake.take()[..] else { panic!() };
    assert_eq!(rendered.text(), "Feeds removed: 1");
    assert!(feed_of(&h, "Title").await.is_none());
}

#[tokio::test]
async fn the_pages_of_everyones_subscriptions_stay_on_everyones() {
    let (h, _) = setup("").await;
    let (theirs, mine) = (open(&h, USER).await, open(&h, OWNER).await);
    for n in 0..6 {
        press_say(&h, USER, theirs, "rss:sub:7", &format!("T{n} https://feeds.test/a")).await;
    }
    run(&h.ctx, rss_press, press(&h, OWNER, mine, "rss:listall:101:0").await.unwrap()).await;
    let done = h.fake.take();
    let list = done.iter().find_map(|sent| match sent {
        Sent::Edit { rendered, .. } => Some(rendered),
        _ => None,
    });
    let pages: Vec<String> = list.unwrap().keyboard()[0]
        .iter()
        .filter_map(|button| match &button.action {
            Action::Callback(data) => Some(data.to_string()),
            _ => None,
        })
        .collect();
    assert_eq!(pages, ["rss:listall:101:5", "rss:listall:101:0", "rss:listall:101:5"]);
}
