//! The feed scheduler: every `RSS_DELAY`, one feed at a time, new items become events. `run_rss`: the loop;
//! `rss_pass`, `rss_feed`: one run, rereading each feed and the subscriber's role before acting; `rss_role`: feeds of
//! users without a role don't run; `same`: last-seen match.

use std::time::Duration;

use rmlx_store::{Record, RssFeed};
use rmlx_types::{ChatRef, Event, OptionValue, Role, Settings};
use tokio::time::{Instant, sleep, timeout_at};
use tokio_util::sync::CancellationToken;
use tracing::{info, warn};

use super::feed::{self, Item};
use super::filter;
use super::{Core, Sched, chat_ref};

const FIRST: Duration = Duration::from_secs(20);
const GAP: Duration = Duration::from_secs(10);
const TRIES: usize = 4;
const GIB: f64 = 1024.0 * 1024.0 * 1024.0;

impl Core {
    pub async fn run_rss(&self, stop: &CancellationToken) {
        let mut state = self.rss.state.subscribe();
        let mut running = *state.borrow() == Sched::Running;
        let mut due = Instant::now() + FIRST;
        loop {
            match stop.run_until_cancelled(timeout_at(due, state.changed())).await {
                None | Some(Ok(Err(_))) => return,
                Some(Ok(Ok(()))) => {
                    let now = *state.borrow_and_update() == Sched::Running;
                    if now && !running {
                        due = Instant::now() + FIRST;
                    }
                    running = now;
                    continue;
                }
                Some(Err(_)) => {}
            }
            if running {
                self.rss_pass(stop).await;
            }
            due = Instant::now() + self.rss_delay();
        }
    }

    fn rss_delay(&self) -> Duration {
        match self.config.get("RSS_DELAY") {
            Some(OptionValue::Int(seconds)) if seconds > 0 => Duration::from_secs(seconds.unsigned_abs()),
            _ => Duration::from_secs(600),
        }
    }

    fn rss_size_limit(&self) -> u64 {
        match self.config.get("RSS_SIZE_LIMIT") {
            Some(OptionValue::Float(gigabytes)) if gigabytes > 0.0 => (gigabytes * GIB) as u64,
            Some(OptionValue::Int(gigabytes)) if gigabytes > 0 => gigabytes.unsigned_abs().saturating_mul(1 << 30),
            _ => 0,
        }
    }

    async fn rss_pass(&self, stop: &CancellationToken) {
        if !self.rss_on() {
            return self.rss.stop();
        }
        let Some(chat) = chat_ref(&*self.config) else {
            warn!("RSS_CHAT not added! Shutting down rss scheduler...");
            return self.rss.stop();
        };
        let mut feeds = match self.tasks.store.load_all::<RssFeed>().await {
            Ok(feeds) => feeds,
            Err(error) => return warn!(%error, "RSS monitor: the feeds weren't read"),
        };
        if feeds.is_empty() {
            self.rss.pause();
            return;
        }
        feeds.sort_by(|a, b| (a.user.0, &a.title).cmp(&(b.user.0, &b.title)));
        let mut all_paused = true;
        for feed in feeds.into_iter().filter(|f| !f.paused) {
            all_paused = false;
            if stop.is_cancelled() || !self.rss_on() {
                return;
            }
            let feed = match self.tasks.store.load::<RssFeed>(&feed.key()).await {
                Ok(Some(feed)) if !feed.paused => feed,
                Ok(_) => continue,
                Err(error) => {
                    warn!(feed = feed.title, %error, "RSS monitor: the feed wasn't read");
                    continue;
                }
            };
            let title = feed.title.clone();
            if let Err(error) = self.rss_feed(feed, chat, stop).await {
                warn!(feed = title, %error, "RSS monitor: the feed failed");
            }
        }
        if all_paused {
            self.rss.pause();
        }
    }

    async fn rss_feed(&self, feed: RssFeed, chat: Option<ChatRef>, stop: &CancellationToken) -> Result<(), String> {
        let role = self.rss_role(&feed, chat).await?;
        let private = self.config.user(feed.user).await.map_err(|e| e.to_string())?.get("ALLOW_PRIVATE_URLS")
            == Some(OptionValue::Bool(true));
        let mut tries = 0;
        let body = loop {
            match self.rss.fetch.get(feed.link.expose(), role, private).await {
                Ok(body) => break body,
                Err(error) if tries + 1 >= TRIES => return Err(error.to_string()),
                Err(_) => tries += 1,
            }
        };
        let parsed = feed::parse(&body);
        let Some(first) = parsed.items.first() else { return Err("no entries found".into()) };
        if same(&feed, first) {
            return Ok(());
        }
        let limit = self.rss_size_limit();
        for item in &parsed.items {
            if same(&feed, item) {
                break;
            }
            if !filter::accepts(&feed.include, &feed.exclude, feed.sensitive, &item.title) {
                continue;
            }
            if feed.command.is_some() && item.size > 0 && limit > 0 && limit < item.size {
                continue;
            }
            if stop.run_until_cancelled(sleep(GAP)).await.is_none() || !self.rss_on() {
                return Ok(());
            }
            self.rss_role(&feed, chat).await?;
            self.tasks.events.emit(Event::RssItem {
                feed: feed.title.clone(),
                user: feed.user,
                command: feed.command.clone(),
                tag: feed.tag.clone(),
                title: item.title.clone(),
                link: item.link.clone(),
                size: item.size,
            });
        }
        let _write = self.rss.lock.lock().await;
        let key = feed.key();
        if let Some(mut stored) = self.tasks.store.load::<RssFeed>(&key).await.map_err(|e| e.to_string())? {
            stored.last_link = Some(first.link.clone());
            stored.last_title = Some(first.title.clone());
            self.tasks.store.save(&stored).await.map_err(|e| e.to_string())?;
            info!(feed = stored.title, last = first.title, "RSS: feed updated");
        }
        Ok(())
    }

    async fn rss_role(&self, feed: &RssFeed, chat: Option<ChatRef>) -> Result<Role, String> {
        self.auth.role(feed.user, chat).await.map_err(|e| format!("the subscriber has no role: {e}"))
    }
}

fn same(feed: &RssFeed, item: &Item) -> bool {
    feed.last_link.as_deref() == Some(&item.link) || feed.last_title.as_deref() == Some(&item.title)
}

#[cfg(test)]
mod tests;
