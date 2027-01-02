//! The `/rss` operations: feeds are per user; only sudo actions reach others', the scheduler and `RSS_CHAT`.
//! `rss_menu`, `rss_list`, `rss_get`: views; `rss_subscribe`, `rss_edit`, `rss_update`, `rss_mine`: own feeds;
//! `rss_theirs`, `rss_everyone`, `rss_delete_users`, `rss_scheduler`, `rss_set_chat`: sudo.

use rmlx_store::{Identity, Record, RssFeed};
use rmlx_types::{Actor, ChatRef, OptionValue, Role, Secret, Settings, UserId};

use super::super::{Core, CoreError};
use super::{Sched, feed, line};
use crate::access::gates::{Refusal, switches};
use crate::config::settings::ConfigError;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Menu {
    pub users: usize,
    pub running: bool,
    pub chat: Option<String>,
}

#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq)]
pub enum Subscribed {
    Taken(String),
    Failed(String),
    Added { feed: RssFeed, name: String, latest: Option<feed::Item> },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Listing {
    pub feeds: Vec<RssFeed>,
    pub total: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Got {
    NoTitle,
    Failed(String),
    Depth,
    Items(Vec<feed::Item>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    Pause,
    Resume,
    Unsubscribe,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Updated {
    pub done: Vec<String>,
    pub missing: Vec<String>,
    pub already: Vec<String>,
}

impl Core {
    async fn rss_door(&self, actor: &Actor, chat: Option<ChatRef>, all: bool) -> Result<Role, CoreError> {
        let op = if all { self.op("rss_all")? } else { self.op("rss")? };
        let role = self.check(actor, op, None, chat).await?;
        switches::command("rss", &*self.config).map_err(CoreError::Refused)?;
        Ok(role)
    }

    fn rss_wake(&self, role: Role) {
        match self.rss.get() {
            Sched::Paused => self.rss.resume(),
            Sched::Stopped if role >= Role::Sudo => {
                self.rss.start();
            }
            _ => {}
        }
    }

    async fn own_feed(&self, actor: &Actor, title: &str) -> Result<Option<RssFeed>, CoreError> {
        Ok(self.tasks.store.load::<RssFeed>(format!("{}:{title}", actor.user.0)).await.map_err(ConfigError::from)?)
    }

    async fn all_feeds(&self) -> Result<Vec<RssFeed>, CoreError> {
        let mut feeds = self.tasks.store.load_all::<RssFeed>().await.map_err(ConfigError::from)?;
        feeds.sort_by(|a, b| (a.user.0, &a.title).cmp(&(b.user.0, &b.title)));
        Ok(feeds)
    }

    async fn own_feeds(&self, actor: &Actor) -> Result<Vec<RssFeed>, CoreError> {
        Ok(self.all_feeds().await?.into_iter().filter(|f| f.user == actor.user).collect())
    }

    async fn apply(&self, change: Change, feed: &RssFeed) -> Result<(), CoreError> {
        match change {
            Change::Unsubscribe => {
                self.tasks.store.remove::<RssFeed>(feed.key()).await.map_err(ConfigError::from)?;
            }
            _ => {
                let mut feed = feed.clone();
                feed.paused = change == Change::Pause;
                self.tasks.store.save(&feed).await.map_err(ConfigError::from)?;
            }
        }
        Ok(())
    }

    pub async fn rss_menu(&self, actor: &Actor, chat: Option<ChatRef>) -> Result<Menu, CoreError> {
        self.rss_door(actor, chat, false).await?;
        let feeds = self.all_feeds().await?;
        let mut users: Vec<UserId> = feeds.iter().map(|f| f.user).collect();
        users.sort_unstable();
        users.dedup();
        let chat = match self.config.get("RSS_CHAT") {
            Some(OptionValue::Str(text)) => Some(text),
            Some(OptionValue::Int(id)) => Some(id.to_string()),
            _ => None,
        };
        Ok(Menu { users: users.len(), running: self.rss.get() != Sched::Stopped && self.rss_wanted().1, chat })
    }

    pub async fn rss_count(&self, actor: &Actor, chat: Option<ChatRef>, all: bool) -> Result<usize, CoreError> {
        self.rss_door(actor, chat, all).await?;
        let feeds = if all { self.all_feeds().await? } else { self.own_feeds(actor).await? };
        Ok(feeds.len())
    }

    pub async fn rss_subscribe(
        &self,
        actor: &Actor,
        chat: Option<ChatRef>,
        tag: Option<String>,
        subs: Vec<line::Subscription>,
    ) -> Result<Vec<Subscribed>, CoreError> {
        let role = self.rss_door(actor, chat, false).await?;
        let private = self.config.user(actor.user).await?.get("ALLOW_PRIVATE_URLS") == Some(OptionValue::Bool(true));
        let mut added = false;
        let mut results = Vec::with_capacity(subs.len());
        for sub in subs {
            if self.own_feed(actor, &sub.title).await?.is_some() {
                results.push(Subscribed::Taken(sub.title));
                continue;
            }
            let body = match self.rss.fetch.get(&sub.link, role, private).await {
                Ok(body) => body,
                Err(error) => {
                    results.push(Subscribed::Failed(error.to_string()));
                    continue;
                }
            };
            let parsed = feed::parse(&body);
            let latest = parsed.items.first().cloned();
            let _write = self.rss.lock.lock().await;
            if self.own_feed(actor, &sub.title).await?.is_some() {
                results.push(Subscribed::Taken(sub.title));
                continue;
            }
            let record = RssFeed {
                user: actor.user,
                title: sub.title,
                link: Secret::new(sub.link),
                last_link: latest.as_ref().map(|item| item.link.clone()),
                last_title: latest.as_ref().map(|item| item.title.clone()),
                include: sub.include,
                exclude: sub.exclude,
                paused: false,
                command: sub.command,
                sensitive: sub.sensitive,
                tag: tag.clone(),
            };
            self.tasks.store.save(&record).await.map_err(ConfigError::from)?;
            added = true;
            results.push(Subscribed::Added { feed: record, name: parsed.title, latest });
        }
        if added {
            self.rss_wake(role);
        }
        Ok(results)
    }

    pub async fn rss_list(
        &self,
        actor: &Actor,
        chat: Option<ChatRef>,
        all: bool,
        start: usize,
    ) -> Result<Listing, CoreError> {
        self.rss_door(actor, chat, all).await?;
        let feeds = if all { self.all_feeds().await? } else { self.own_feeds(actor).await? };
        let total = feeds.len();
        Ok(Listing { feeds: feeds.into_iter().skip(start).take(5).collect(), total })
    }

    pub async fn rss_has(&self, actor: &Actor, chat: Option<ChatRef>, title: &str) -> Result<bool, CoreError> {
        self.rss_door(actor, chat, false).await?;
        Ok(self.own_feed(actor, title).await?.is_some())
    }

    pub async fn rss_get(
        &self,
        actor: &Actor,
        chat: Option<ChatRef>,
        title: &str,
        count: usize,
    ) -> Result<Got, CoreError> {
        let role = self.rss_door(actor, chat, false).await?;
        let Some(record) = self.own_feed(actor, title).await? else { return Ok(Got::NoTitle) };
        if count == 0 {
            return Ok(Got::NoTitle);
        }
        let private = self.config.user(actor.user).await?.get("ALLOW_PRIVATE_URLS") == Some(OptionValue::Bool(true));
        let body = match self.rss.fetch.get(record.link.expose(), role, private).await {
            Ok(body) => body,
            Err(error) => return Ok(Got::Failed(error.to_string())),
        };
        let parsed = feed::parse(&body);
        if count > parsed.items.len() {
            return Ok(Got::Depth);
        }
        Ok(Got::Items(parsed.items.into_iter().take(count).collect()))
    }

    pub async fn rss_edit(
        &self,
        actor: &Actor,
        chat: Option<ChatRef>,
        edits: Vec<line::Edit>,
    ) -> Result<Vec<bool>, CoreError> {
        self.rss_door(actor, chat, false).await?;
        let _write = self.rss.lock.lock().await;
        let mut done = Vec::with_capacity(edits.len());
        for edit in edits {
            let Some(mut record) = self.own_feed(actor, &edit.title).await? else {
                done.push(false);
                continue;
            };
            if let Some(command) = edit.command {
                record.command = command;
            }
            if let Some(include) = edit.include {
                record.include = include;
            }
            if let Some(exclude) = edit.exclude {
                record.exclude = exclude;
            }
            if let Some(sensitive) = edit.sensitive {
                record.sensitive = sensitive;
            }
            self.tasks.store.save(&record).await.map_err(ConfigError::from)?;
            done.push(true);
        }
        Ok(done)
    }

    pub async fn rss_update(
        &self,
        actor: &Actor,
        chat: Option<ChatRef>,
        titles: &[String],
        change: Change,
    ) -> Result<Updated, CoreError> {
        let role = self.rss_door(actor, chat, false).await?;
        let _write = self.rss.lock.lock().await;
        let mut feeds = self.all_feeds().await?;
        let mut updated = Updated::default();
        for title in titles {
            let found = feeds.iter().position(|f| f.user == actor.user && f.title == *title).or_else(|| {
                (role >= Role::Sudo)
                    .then(|| {
                        feeds
                            .iter()
                            .enumerate()
                            .filter(|(_, f)| f.title == *title)
                            .min_by_key(|(_, f)| f.user.0)
                            .map(|(at, _)| at)
                    })
                    .flatten()
            });
            let Some(at) = found else {
                updated.missing.push(title.clone());
                continue;
            };
            let paused = feeds[at].paused;
            if (change == Change::Pause && paused) || (change == Change::Resume && !paused) {
                updated.already.push(title.clone());
                continue;
            }
            self.apply(change, &feeds[at]).await?;
            if change == Change::Unsubscribe {
                feeds.remove(at);
            } else {
                feeds[at].paused = change == Change::Pause;
            }
            updated.done.push(title.clone());
        }
        if change == Change::Resume && !updated.done.is_empty() {
            self.rss_wake(role);
        }
        Ok(updated)
    }

    pub async fn rss_mine(&self, actor: &Actor, chat: Option<ChatRef>, change: Change) -> Result<usize, CoreError> {
        let role = self.rss_door(actor, chat, false).await?;
        let _write = self.rss.lock.lock().await;
        let mut changed = 0;
        for feed in self.own_feeds(actor).await? {
            if !moves(change, &feed) {
                continue;
            }
            self.apply(change, &feed).await?;
            changed += 1;
        }
        if change == Change::Resume {
            self.rss_wake(role);
        }
        Ok(changed)
    }

    pub async fn rss_theirs(
        &self,
        actor: &Actor,
        chat: Option<ChatRef>,
        telegram_id: i64,
        change: Change,
    ) -> Result<usize, CoreError> {
        let role = self.rss_door(actor, chat, true).await?;
        let _write = self.rss.lock.lock().await;
        let store = &self.tasks.store;
        let Some(identity) =
            store.load::<Identity>(format!("telegram:{telegram_id}")).await.map_err(ConfigError::from)?
        else {
            return Ok(0);
        };
        let mut changed = 0;
        for feed in self.all_feeds().await?.iter().filter(|f| f.user == identity.user && moves(change, f)) {
            self.apply(change, feed).await?;
            changed += 1;
        }
        if change == Change::Resume {
            self.rss_wake(role);
        }
        Ok(changed)
    }

    pub async fn rss_everyone(&self, actor: &Actor, chat: Option<ChatRef>, change: Change) -> Result<usize, CoreError> {
        let role = self.rss_door(actor, chat, true).await?;
        let _write = self.rss.lock.lock().await;
        let mut changed = 0;
        for feed in self.all_feeds().await? {
            if !moves(change, &feed) {
                continue;
            }
            self.apply(change, &feed).await?;
            changed += 1;
        }
        match change {
            Change::Pause => self.rss.pause(),
            Change::Resume => self.rss_wake(role),
            Change::Unsubscribe => {}
        }
        Ok(changed)
    }

    pub async fn rss_delete_users(
        &self,
        actor: &Actor,
        chat: Option<ChatRef>,
        telegram_ids: &[i64],
    ) -> Result<usize, CoreError> {
        self.rss_door(actor, chat, true).await?;
        let _write = self.rss.lock.lock().await;
        let feeds = self.all_feeds().await?;
        let mut removed = 0;
        for id in telegram_ids {
            let Some(identity) =
                self.tasks.store.load::<Identity>(format!("telegram:{id}")).await.map_err(ConfigError::from)?
            else {
                continue;
            };
            for feed in feeds.iter().filter(|f| f.user == identity.user) {
                self.apply(Change::Unsubscribe, feed).await?;
                removed += 1;
            }
        }
        Ok(removed)
    }

    pub async fn rss_scheduler(&self, actor: &Actor, chat: Option<ChatRef>, on: bool) -> Result<bool, CoreError> {
        self.rss_door(actor, chat, true).await?;
        if on {
            if !self.rss_wanted().1 {
                return Err(CoreError::Refused(Refusal::new("tg_rss.no_chat", &[])));
            }
            return Ok(self.rss.start());
        }
        let was = self.rss.get();
        self.rss.state.send_replace(Sched::Stopped);
        Ok(was != Sched::Stopped)
    }

    pub async fn rss_set_chat(&self, actor: &Actor, chat: Option<ChatRef>, at: ChatRef) -> Result<String, CoreError> {
        self.rss_door(actor, chat, true).await?;
        let text = at.thread.map_or_else(|| at.chat.to_string(), |thread| format!("{}|{}", at.chat, thread));
        self.config.set("RSS_CHAT", Some(OptionValue::Str(text.clone()))).await?;
        if self.rss.get() == Sched::Stopped {
            self.rss.start();
        }
        Ok(text)
    }
}

fn moves(change: Change, feed: &RssFeed) -> bool {
    match change {
        Change::Unsubscribe => true,
        Change::Pause => !feed.paused,
        Change::Resume => feed.paused,
    }
}

#[cfg(test)]
mod tests;
