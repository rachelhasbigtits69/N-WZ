//! Tests of `/rss` ownership, sudo actions, subscribing and setting the chat.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use rmlx_store::{Setting, Store};

use super::*;
use crate::core::rss::fetch::{Fetch, FetchError};
use crate::core::tests::{OTHER, SUDO, Setup, USER, actor, setup_with};

#[derive(Debug, Default)]
struct Feeds(Mutex<HashMap<String, String>>);

#[async_trait]
impl Fetch for Feeds {
    async fn get(&self, url: &str, _: Role, _: bool) -> Result<String, FetchError> {
        self.0.lock().unwrap().get(url).cloned().ok_or(FetchError::Status(404))
    }
}

type Served = (tempfile::TempDir, Arc<dyn Store>, Core);

async fn served(urls: &[&str]) -> Served {
    let Setup { _dir, store, core, .. } = setup_with("").await;
    let feeds = Arc::new(Feeds(Mutex::new(urls.iter().map(|url| ((*url).to_owned(), body())).collect())));
    (_dir, store, core.with_rss_fetch(Arc::clone(&feeds) as _))
}

fn body() -> String {
    "<rss><channel><title>T</title>\
     <item><title>first</title><link>https://x/1</link></item>\
     <item><title>second</title><link>https://x/2</link></item>\
     <item><title>third</title><link>https://x/3</link></item>\
     </channel></rss>"
        .into()
}

fn sub(title: &str, link: &str) -> line::Subscription {
    line::Subscription {
        title: title.into(),
        link: link.into(),
        command: None,
        include: Vec::new(),
        exclude: Vec::new(),
        sensitive: false,
    }
}

#[tokio::test]
async fn a_feed_is_its_owners_and_the_sudo_actions_need_sudo() {
    let (_dir, store, core) = served(&["https://x/f"]).await;
    let added = core.rss_subscribe(&actor(USER), None, None, vec![sub("mine", "https://x/f")]).await;
    assert!(matches!(added.as_deref(), Ok([Subscribed::Added { .. }])));

    let other = actor(OTHER);
    let paused = core.rss_update(&other, None, &["mine".to_owned()], Change::Pause).await.unwrap();
    assert_eq!((paused.missing, paused.done, paused.already), (vec!["mine".to_owned()], Vec::new(), Vec::new()));
    let edit = line::Edit { title: "mine".into(), ..line::Edit::default() };
    assert_eq!(core.rss_edit(&other, None, vec![edit]).await.unwrap(), [false]);
    assert_eq!(core.rss_list(&other, None, false, 0).await.unwrap().total, 0);
    assert_eq!(core.rss_get(&other, None, "mine", 3).await.unwrap(), Got::NoTitle);

    let paused = core.rss_update(&actor(SUDO), None, &["mine".to_owned()], Change::Pause).await.unwrap();
    assert_eq!(paused.done, ["mine".to_owned()]);
    let stored = store.load::<RssFeed>(format!("{}:mine", USER.0)).await.unwrap().unwrap();
    assert!(stored.paused);

    for refused in [
        core.rss_everyone(&other, None, Change::Pause).await.unwrap_err().key(),
        core.rss_scheduler(&other, None, true).await.unwrap_err().key(),
        core.rss_delete_users(&other, None, &[101]).await.unwrap_err().key(),
        core.rss_set_chat(&other, None, ChatRef { chat: -100, thread: None }).await.unwrap_err().key(),
    ] {
        assert_eq!(refused, "auth.sudo_only");
    }
}

#[tokio::test]
async fn subscribe_stores_the_first_item_and_reports_a_taken_title_and_a_failed_fetch() {
    let (_dir, store, core) = served(&["https://x/f"]).await;
    let subs = vec![sub("t", "https://x/f"), sub("t", "https://x/f"), sub("dead", "https://x/none")];
    let results = core.rss_subscribe(&actor(USER), None, Some("@sub".into()), subs).await.unwrap();
    let Subscribed::Added { feed, name, latest } = &results[0] else { panic!("the first line subscribes") };
    assert_eq!(*name, "T");
    assert_eq!(feed.tag.as_deref(), Some("@sub"));
    assert_eq!(latest, &Some(parsed()[0].clone()));
    assert_eq!(results[1], Subscribed::Taken("t".into()));
    assert!(matches!(&results[2], Subscribed::Failed(message) if !message.is_empty()));

    let stored = store.load::<RssFeed>(format!("{}:t", USER.0)).await.unwrap().unwrap();
    assert_eq!((stored.last_link.as_deref(), stored.last_title.as_deref()), (Some("https://x/1"), Some("first")));
    assert_eq!(store.load::<RssFeed>(format!("{}:dead", USER.0)).await.unwrap(), None);
}

#[tokio::test]
async fn checking_starts_only_once_a_chat_is_set_and_set_chat_stores_it_with_its_thread() {
    let (_dir, store, core) = served(&[]).await;
    assert_eq!(core.rss_scheduler(&actor(SUDO), None, true).await.unwrap_err().key(), "tg_rss.no_chat");
    assert!(!core.rss_menu(&actor(SUDO), None).await.unwrap().running);
    let chat = ChatRef { chat: -100123, thread: Some(7) };
    assert_eq!(core.rss_set_chat(&actor(SUDO), None, chat).await.unwrap(), "-100123|7");
    assert!(core.rss_menu(&actor(SUDO), None).await.unwrap().running);
    let stored = store.load::<Setting>("RSS_CHAT").await.unwrap().unwrap();
    assert_eq!(stored.value, OptionValue::Str("-100123|7".into()));
}

fn parsed() -> Vec<feed::Item> {
    feed::parse(&body()).items
}
