//! Tests of scheduler passes: new items, role checks, pausing, mid-pass changes and links never logged.

use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};

use async_trait::async_trait;
use rmlx_store::RssFeed;
use rmlx_types::{Event, Role, Secret, UserId};
use tokio::sync::broadcast::Receiver;
use tokio_util::sync::CancellationToken;

use super::*;
use crate::core::rss::fetch::{Fetch, FetchError};
use crate::core::tests::{OTHER, OWNER, Setup, USER, actor, setup_with};

#[derive(Debug, Default)]
struct Feeds {
    bodies: Mutex<HashMap<String, String>>,
    calls: AtomicUsize,
}

#[async_trait]
impl Fetch for Feeds {
    async fn get(&self, url: &str, _: Role, _: bool) -> Result<String, FetchError> {
        self.calls.fetch_add(1, SeqCst);
        self.bodies.lock().unwrap().get(url).cloned().ok_or(FetchError::Status(404))
    }
}

fn rss(items: &[(&str, &str, &str)]) -> String {
    let items: String = items
        .iter()
        .map(|(title, link, size)| {
            format!("<item><title>{title}</title><link>{link}</link><description>Size: {size}</description></item>")
        })
        .collect();
    format!("<rss><channel><title>T</title>{items}</channel></rss>")
}

fn feed(user: UserId, title: &str, last: &str, command: Option<&str>) -> RssFeed {
    RssFeed {
        user,
        title: title.into(),
        link: Secret::new(format!("https://feeds.test/{title}")),
        last_link: Some(last.into()),
        last_title: Some("old".into()),
        include: Vec::new(),
        exclude: Vec::new(),
        paused: false,
        command: command.map(Into::into),
        sensitive: false,
        tag: Some("@sub".into()),
    }
}

fn items(rx: &mut Receiver<std::sync::Arc<Event>>) -> Vec<String> {
    let mut found = Vec::new();
    while let Ok(event) = rx.try_recv() {
        if let Event::RssItem { title, .. } = &*event {
            found.push(title.clone());
        }
    }
    found
}

type Served = (tempfile::TempDir, std::sync::Arc<dyn rmlx_store::Store>, Core, std::sync::Arc<Feeds>);

async fn serve(toml: &str, feeds: &[(&str, String)]) -> Served {
    let Setup { _dir, store, core, .. } = setup_with(toml).await;
    let served = std::sync::Arc::new(Feeds::default());
    for (title, body) in feeds {
        served.bodies.lock().unwrap().insert(format!("https://feeds.test/{title}"), body.clone());
    }
    (_dir, store, core.with_rss_fetch(std::sync::Arc::clone(&served) as _), served)
}

#[tokio::test(start_paused = true)]
async fn new_items_come_out_in_feed_order_and_the_last_link_moves() {
    let body = rss(&[
        ("new2", "https://x/new2", "1 MB"),
        ("big", "https://x/big", "2 GB"),
        ("new1", "https://x/new1", "1 MB"),
        ("old", "https://x/old", "1 MB"),
    ]);
    let (_dir, store, core, _) =
        serve("RSS_CHAT = \"-100\"\nRSS_SIZE_LIMIT = 1.0", &[("a", body.clone()), ("p", body)]).await;
    store.save(&feed(USER, "a", "https://x/old", Some("/mirror"))).await.unwrap();
    store.save(&RssFeed { paused: true, ..feed(OTHER, "p", "https://x/old", Some("/mirror")) }).await.unwrap();
    let mut rx = core.events();
    core.rss_pass(&CancellationToken::new()).await;
    assert_eq!(items(&mut rx), ["new2", "new1"], "the oversized item is skipped and the paused feed gives none");
    let stored = store.load::<RssFeed>(format!("{}:a", USER.0)).await.unwrap().unwrap();
    assert_eq!(stored.last_link.as_deref(), Some("https://x/new2"));
    let paused = store.load::<RssFeed>(format!("{}:p", OTHER.0)).await.unwrap().unwrap();
    assert_eq!(paused.last_link.as_deref(), Some("https://x/old"));
}

#[derive(Clone, Default)]
struct Lines(std::sync::Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Lines {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[tokio::test(start_paused = true)]
async fn an_items_link_is_never_logged() {
    let lines = Lines::default();
    let writer = lines.clone();
    let subscriber = tracing_subscriber::fmt().with_ansi(false).with_writer(move || writer.clone()).finish();
    let _logging = tracing::subscriber::set_default(subscriber);
    let body = rss(&[("new", "https://t.test/dl?id=1&amp;passkey=pk-0451", "1 MB"), ("old", "https://x/old", "1 MB")]);
    let (_dir, store, core, _) = serve("RSS_CHAT = \"-100\"", &[("a", body)]).await;
    store.save(&feed(USER, "a", "https://x/old", Some("/mirror"))).await.unwrap();
    core.rss_pass(&CancellationToken::new()).await;
    let text = String::from_utf8(lines.0.lock().unwrap().clone()).unwrap();
    assert!(text.contains("RSS: feed updated"), "{text}");
    assert!(!text.contains("pk-0451"), "a private tracker's passkey was logged: {text}");
}

#[tokio::test(start_paused = true)]
async fn a_subscriber_without_a_role_runs_nothing_and_fetches_nothing() {
    let body = rss(&[("new", "https://x/new", "1 MB"), ("old", "https://x/old", "1 MB")]);
    let (_dir, store, core, served) = serve("RSS_CHAT = \"-100\"", &[("gone", body)]).await;
    let stranger = UserId(999);
    store.save(&feed(stranger, "gone", "https://x/old", Some("/mirror"))).await.unwrap();
    let mut rx = core.events();
    core.rss_pass(&CancellationToken::new()).await;
    assert!(items(&mut rx).is_empty());
    assert_eq!(served.calls.load(SeqCst), 0);
    let stored = store.load::<RssFeed>(format!("{}:gone", stranger.0)).await.unwrap().unwrap();
    assert_eq!(stored.last_link.as_deref(), Some("https://x/old"), "the feed waits for its subscriber's role");
}

#[tokio::test(start_paused = true)]
async fn the_switch_and_a_new_chat_work_without_a_restart() {
    let body = rss(&[("new", "https://x/new", "1 MB"), ("old", "https://x/old", "1 MB")]);
    let (_dir, store, core, _) = serve("DISABLE_RSS = true", &[("a", body)]).await;
    store.save(&feed(USER, "a", "https://x/old", Some("/mirror"))).await.unwrap();
    let owner = actor(OWNER);
    let disable = |off| core.set_bot_setting(&owner, None, "DISABLE_RSS", Some(OptionValue::Bool(off)));
    let chat = |id: &str| core.set_bot_setting(&owner, None, "RSS_CHAT", Some(OptionValue::Str(id.into())));
    assert_eq!(core.rss.get(), Sched::Stopped);
    chat("-100").await.unwrap();
    assert_eq!(core.rss.get(), Sched::Stopped, "a chat doesn't start RSS that is switched off");
    disable(false).await.unwrap();
    assert_eq!(core.rss.get(), Sched::Running);
    let mut rx = core.events();
    disable(true).await.unwrap();
    assert_eq!(core.rss.get(), Sched::Stopped);
    core.rss_pass(&CancellationToken::new()).await;
    assert!(items(&mut rx).is_empty());

    chat("").await.unwrap();
    disable(false).await.unwrap();
    core.rss_pass(&CancellationToken::new()).await;
    assert_eq!(core.rss.get(), Sched::Stopped, "no chat");
    chat("-100").await.unwrap();
    assert_eq!(core.rss.get(), Sched::Running);
    core.rss_pass(&CancellationToken::new()).await;
    assert_eq!(items(&mut rx), ["new"]);
    core.rss.stop();
    core.set_bot_setting(&owner, None, "QUEUE_ALL", Some(OptionValue::Int(2))).await.unwrap();
    assert_eq!(core.rss.get(), Sched::Stopped, "another setting leaves a stop by hand alone");
}

#[tokio::test(start_paused = true)]
async fn the_scheduler_stops_without_an_rss_chat_and_pauses_without_feeds() {
    let (_dir, _, core, _) = serve("", &[]).await;
    core.rss_pass(&CancellationToken::new()).await;
    assert_eq!(core.rss.get(), Sched::Stopped);
    let (_dir, _, core, _) = serve("RSS_CHAT = \"-100\"", &[]).await;
    core.rss_pass(&CancellationToken::new()).await;
    assert_eq!(core.rss.get(), Sched::Paused);
}

#[tokio::test(start_paused = true)]
async fn a_feed_paused_removed_or_edited_during_a_pass_runs_as_it_is_at_its_turn() {
    let titles = ["a", "b", "c", "d"];
    let feeds =
        titles.map(|t| (t, rss(&[(&format!("new {t}"), "https://x/new", "1 MB"), ("old", "https://x/old", "1 MB")])));
    let (_dir, store, core, _) = serve("RSS_CHAT = \"-100\"", &feeds).await;
    for title in titles {
        store.save(&feed(USER, title, "https://x/old", Some("/mirror"))).await.unwrap();
    }
    let mut rx = core.events();
    let change = async {
        sleep(GAP / 2).await;
        store.save(&RssFeed { paused: true, ..feed(USER, "b", "https://x/old", None) }).await.unwrap();
        store.delete(rmlx_store::Collection::Rss, &feed(USER, "c", "", None).key()).await.unwrap();
        store
            .save(&RssFeed { exclude: vec![vec!["new".into()]], ..feed(USER, "d", "https://x/old", None) })
            .await
            .unwrap();
    };
    let stop = CancellationToken::new();
    tokio::join!(core.rss_pass(&stop), change);
    assert_eq!(items(&mut rx), ["new a"]);
}
