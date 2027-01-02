//! Live status messages, one per chat or user, edited as tasks change. `Live`: `open`, `refresh`, `close`, `press`,
//! `render`, `run`, `added`, `resend`; the listing door is asked again at every edit, which comes
//! sooner once a new task has its name; `list`, `rows`: task data.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use rmlx_engine::core::CoreError;
use rmlx_engine::core::tasks::TaskInfo;
use rmlx_types::{Actor, ChatRef, Event, OptionValue, Origin, Settings, Surface, UserId};
use tokio::sync::broadcast::{Receiver, error::RecvError};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;
use tracing::warn;

use crate::client::transport::{MessageRef, TransportError};
use crate::dispatch::callback::Menu;
use crate::dispatch::handler::{Ctx, HandlerError};
use crate::ui::banner;
use crate::ui::render::{Rendered, Tr};
use crate::ui::status::{Env, FILTERS, Row, View, overview, page};
use crate::ui::unfinished::safe;

const HURRY: Duration = Duration::from_secs(5);
const MENU_LIFE: Duration = Duration::from_secs(7 * 86_400);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Key {
    Chat(i64),
    User(UserId),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Scope {
    All,
    Of(UserId),
}

type PageKey = (Scope, View, bool, bool);

#[derive(Debug, Clone)]
struct Entry {
    at: MessageRef,
    actor: Actor,
    scope: Scope,
    view: View,
    shown: Rendered,
    photo: bool,
}

#[derive(Debug, Default)]
pub struct Live {
    entries: Mutex<HashMap<Key, Entry>>,
    #[cfg(test)]
    renders: std::sync::atomic::AtomicUsize,
}

impl Live {
    fn lock(&self) -> MutexGuard<'_, HashMap<Key, Entry>> {
        self.entries.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub async fn open(
        &self,
        ctx: &Ctx,
        key: Key,
        to: ChatRef,
        reply_to: Option<i64>,
        actor: Actor,
        scope: Scope,
    ) -> Result<bool, HandlerError> {
        let mut view = self.lock().get(&key).map(|e| e.view.clone()).unwrap_or_default();
        (view.mine, view.info) = (matches!(key, Key::User(_)), false);
        let tasks = list(ctx, actor, to, scope).await?;
        let Some(shown) = self.render(ctx, &tasks, &mut view, banner::on(ctx), safe(ctx, to.chat)).await else {
            self.close(ctx, key, None, scope).await;
            return Ok(false);
        };
        let (at, photo) = banner::post(ctx, to, reply_to, &shown).await?;
        ctx.menus.open(at.chat.chat, at.id, Menu { area: "status", owner: None, expires: ctx.clock.now() + MENU_LIFE });
        let old = self.lock().insert(key, Entry { at, actor, scope, view, shown, photo });
        if let Some(old) = old {
            ctx.menus.close(old.at.chat.chat, old.at.id);
            if let Err(error) = ctx.transport.delete(old.at).await {
                warn!(%error, "the old status wasn't deleted");
            }
        }
        Ok(true)
    }

    pub async fn refresh(&self, ctx: &Ctx) {
        let entries: Vec<(Key, Entry)> = self.lock().iter().map(|(k, e)| (*k, e.clone())).collect();
        let mut pages: HashMap<PageKey, Option<(Rendered, View)>> = HashMap::new();
        for (key, entry) in entries {
            let tasks = match list(ctx, entry.actor, entry.at.chat, entry.scope).await {
                Ok(tasks) => tasks,
                Err(error) => {
                    warn!(%error, "a live status lost its listing");
                    self.remove(ctx, key, Some(entry.at));
                    continue;
                }
            };
            let safe = safe(ctx, entry.at.chat.chat);
            let page_key = (entry.scope, entry.view.clone(), entry.photo, safe);
            let page = match pages.get(&page_key) {
                Some(page) => page.clone(),
                None => {
                    let mut view = entry.view.clone();
                    let page = self.render(ctx, &tasks, &mut view, entry.photo, safe).await.map(|r| (r, view));
                    pages.insert(page_key, page.clone());
                    page
                }
            };
            self.show(ctx, key, entry, page).await;
        }
    }

    async fn show(&self, ctx: &Ctx, key: Key, entry: Entry, page: Option<(Rendered, View)>) {
        let Some((rendered, view)) = page else { return self.close(ctx, key, Some(entry.at), entry.scope).await };
        if rendered != entry.shown {
            match banner::edit(ctx, entry.at, &rendered, entry.photo).await {
                Ok(()) => {}
                Err(TransportError::Gone | TransportError::Blocked | TransportError::Deactivated) => {
                    self.remove(ctx, key, Some(entry.at));
                    return;
                }
                Err(error) => return warn!(%error, "the status wasn't edited"),
            }
        }
        if let Some(live) = self.lock().get_mut(&key).filter(|e| e.at == entry.at) {
            (live.shown, live.view) = (rendered, view);
        }
    }

    fn remove(&self, ctx: &Ctx, key: Key, at: Option<MessageRef>) -> Option<MessageRef> {
        let mut entries = self.lock();
        let entry = entries.get(&key).filter(|e| at.is_none_or(|at| e.at == at))?;
        ctx.menus.close(entry.at.chat.chat, entry.at.id);
        entries.remove(&key).map(|e| e.at)
    }

    async fn close(&self, ctx: &Ctx, key: Key, at: Option<MessageRef>, scope: Scope) {
        if let Some(at) = self.remove(ctx, key, at).filter(|_| scope == Scope::All)
            && let Err(error) = ctx.transport.delete(at).await
        {
            warn!(%error, "the finished status wasn't deleted");
        }
    }

    pub async fn press(&self, ctx: &Ctx, at: MessageRef, action: &str, arg: &str) -> Result<bool, HandlerError> {
        let found = self.lock().iter().find(|(_, e)| e.at == at).map(|(k, e)| (*k, e.clone()));
        let Some((key, mut entry)) = found else { return Ok(false) };
        let tasks = list(ctx, entry.actor, at.chat, entry.scope).await?;
        let view = &mut entry.view;
        view.info = action == "ov";
        match action {
            "nex" => view.page += view.step,
            "pre" => view.page -= view.step,
            "ps" => view.step = arg.parse().unwrap_or(1).clamp(1, 15),
            "st" => view.filter = FILTERS.into_iter().find(|f| *f == arg).unwrap_or("ALL"),
            _ => {}
        }
        let mut view = entry.view.clone();
        let safe = safe(ctx, at.chat.chat);
        let page = self.render(ctx, &tasks, &mut view, entry.photo, safe).await.map(|r| (r, view));
        self.show(ctx, key, entry, page).await;
        Ok(true)
    }

    async fn render(
        &self,
        ctx: &Ctx,
        tasks: &[TaskInfo],
        view: &mut View,
        banner: bool,
        safe: bool,
    ) -> Option<Rendered> {
        #[cfg(test)]
        self.renders.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        if tasks.is_empty() {
            return None;
        }
        let rows = rows(ctx, tasks).await;
        let (tr, stats) = (bot_tr(ctx), ctx.stats.latest());
        if view.info {
            return Some(overview(&tr, &rows, &stats));
        }
        let limit = banner::limit(usize::try_from(int(ctx, "STATUS_LIMIT")).unwrap_or(1), banner);
        page(&rows, view, &Env { tr: &tr, now: ctx.clock.now(), stats: &stats, limit, safe })
    }

    pub async fn run(&self, ctx: &Ctx, mut events: Receiver<Arc<Event>>, stop: &CancellationToken) {
        let mut last = Instant::now();
        let mut fresh = HashSet::new();
        let mut hurry = false;
        loop {
            let every = Duration::from_secs(u64::try_from(int(ctx, "STATUS_UPDATE_INTERVAL")).unwrap_or(15));
            let every = if hurry { every.min(HURRY) } else { every };
            tokio::select! {
                () = stop.cancelled() => return,
                () = tokio::time::sleep_until(last + every) => {
                    self.refresh(ctx).await;
                    last = Instant::now();
                    hurry = false;
                }
                event = events.recv() => match event {
                    Ok(event) => match &*event {
                        Event::TaskAdded(id) => {
                            fresh.insert(*id);
                            self.added(ctx, *id).await;
                        }
                        Event::TaskChanged(id) if fresh.contains(id) => {
                            if ctx.core.task(*id).is_none_or(|task| !task.name.is_empty()) {
                                fresh.remove(id);
                                hurry = true;
                            }
                        }
                        Event::TaskDone { task: id, .. } | Event::TaskFailed { task: id, .. } | Event::TaskCancelled(id) => {
                            fresh.remove(id);
                        }
                        _ => {}
                    },
                    Err(RecvError::Lagged(_)) => {}
                    Err(RecvError::Closed) => return,
                },
            }
        }
    }

    async fn added(&self, ctx: &Ctx, id: rmlx_types::TaskId) {
        let Some(task) = ctx.core.task(id) else { return };
        let Origin::Telegram { chat, message } = task.origin else { return };
        if task.opts.multi <= 1 {
            self.resend(ctx, chat, message, task.owner).await;
        }
    }

    pub async fn resend(&self, ctx: &Ctx, chat: ChatRef, message: i64, owner: UserId) {
        let key = Key::Chat(chat.chat);
        let live = self.lock().get(&key).map(|e| (e.actor, e.scope));
        let (actor, scope) = live.unwrap_or((Actor { user: owner, surface: Surface::Telegram }, Scope::All));
        if let Err(error) = self.open(ctx, key, chat, Some(message), actor, scope).await {
            warn!(%error, "the status wasn't sent");
        }
    }
}

fn bot_tr(ctx: &Ctx) -> Tr {
    Tr::new(Arc::clone(&ctx.i18n), &*ctx.config)
}

async fn rows(ctx: &Ctx, tasks: &[TaskInfo]) -> Vec<Row> {
    let tr = bot_tr(ctx);
    let mut telegram = HashMap::new();
    let mut rows = Vec::with_capacity(tasks.len());
    for task in tasks {
        let id = match telegram.get(&task.owner) {
            Some(id) => *id,
            None => {
                let id = ctx.core.telegram_id(task.owner).await.unwrap_or_default();
                telegram.insert(task.owner, id);
                id
            }
        };
        rows.push(Row { task: task.clone(), telegram: id, by: ctx.tag(&tr, id) });
    }
    rows
}

fn int(ctx: &Ctx, key: &str) -> i64 {
    match ctx.config.get(key) {
        Some(OptionValue::Int(n)) => n.max(1),
        _ => 1,
    }
}

async fn list(ctx: &Ctx, actor: Actor, chat: ChatRef, scope: Scope) -> Result<Vec<TaskInfo>, CoreError> {
    let all = scope != Scope::Of(actor.user);
    let mut tasks = ctx.core.list(&actor, Some(chat), all).await?;
    if let Scope::Of(user) = scope {
        tasks.retain(|t| t.owner == user);
    }
    Ok(tasks)
}

#[cfg(test)]
mod tests;
