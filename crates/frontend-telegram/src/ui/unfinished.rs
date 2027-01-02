//! Handles tasks cut off by the last stop. `run`: once at start; `resume`: with `INC_TASK_RESUME`, takes them up as the
//! owner, rechecking roles and limits but not counting them towards today again; `notify`: with `INC_TASK_NOTIFY`,
//! lists each chat's task links, leaving sources out under `DELETE_LINKS` or `SAFE_MODE`. `on`: reads a switch; `safe`:
//! whether `SAFE_MODE` hides names and links in a chat. Tasks from uploaded torrent, NZB or DLC files
//! can't resume, so their sender is asked for the file again.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use rmlx_store::StoredTask;
use rmlx_types::{Actor, ChatRef, OptionValue, Settings, Source, State, Surface, UserId};
use tracing::warn;

use crate::commands::system::restart;
use crate::dispatch::handler::Ctx;
use crate::ui::render::{self, Rendered, Tr};
use crate::ui::started::{Url, delete_links_on, source_url};
use crate::ui::status::link;

type TaskLinks = (Option<String>, Option<String>);

const NOTICE_BYTES: usize = 4000;

pub async fn run(ctx: &Arc<Ctx>, tasks: Vec<StoredTask>, restarted: Option<(i64, Vec<ChatRef>)>) {
    let (restart_chat, others) = match restarted {
        Some((chat, others)) => (Some(chat), others),
        None => (None, Vec::new()),
    };
    let notified = Box::pin(resume_and_notify(ctx, tasks, restart_chat)).await;
    if others.is_empty() {
        return;
    }
    let tr = Tr::new(Arc::clone(&ctx.i18n), &*ctx.config);
    let head = restart::restarted_header(ctx, &tr, "restart.other", ctx.clock.now());
    for chat in others.into_iter().filter(|c| !notified.contains(&c.chat)) {
        if let Err(error) = ctx.transport.send(chat, None, &head).await {
            warn!(%error, chat = chat.chat, "the restart notice");
        }
    }
}

async fn resume_and_notify(ctx: &Ctx, tasks: Vec<StoredTask>, restart_chat: Option<i64>) -> Vec<i64> {
    let unfinished = |t: &StoredTask| t.state != State::Seeding && t.spec.origin.telegram().is_some();
    let tasks: Vec<_> = tasks.into_iter().filter(unfinished).collect();
    if tasks.is_empty() {
        return Vec::new();
    }
    if on(ctx, "INC_TASK_RESUME") {
        for task in &tasks {
            resume(ctx, task).await;
        }
    }
    if !on(ctx, "INC_TASK_NOTIFY") {
        return Vec::new();
    }
    notify(ctx, &tasks, restart_chat).await
}

pub(crate) fn on(ctx: &Ctx, key: &str) -> bool {
    ctx.config.get(key) == Some(OptionValue::Bool(true))
}

pub(crate) fn safe(ctx: &Ctx, chat: i64) -> bool {
    chat < 0 && on(ctx, "SAFE_MODE")
}

async fn resume(ctx: &Ctx, task: &StoredTask) {
    let Some((chat, message)) = task.spec.origin.telegram() else { return };
    if stripped(&task.spec.source) {
        let text = Rendered::from(ctx.tr(task.spec.owner).await.get("tg_done.resend", &[]));
        if let Err(error) = ctx.transport.send(chat, Some(message), &text).await {
            warn!(%error, "the request for the file wasn't sent");
        }
        return;
    }
    let actor = Actor { user: task.spec.owner, surface: Surface::Telegram };
    if let Err(error) = Box::pin(ctx.core.resume(&actor, Some(chat), task)).await {
        warn!(%error, task = %task.id, "an unfinished task wasn't resumed");
        let tr = ctx.tr(task.spec.owner).await;
        if let Err(error) = ctx.transport.send(chat, Some(message), &render::error(&tr, &error)).await {
            warn!(%error, "the resume refusal wasn't sent");
        }
    }
    tokio::time::sleep(Duration::from_secs(1)).await;
}

fn stripped(source: &Source) -> bool {
    match source {
        Source::TorrentFile(bytes) | Source::NzbFile(bytes) | Source::DlcFile(bytes) => bytes.is_empty(),
        Source::Bulk(sources) => sources.iter().any(stripped),
        _ => false,
    }
}

async fn notify(ctx: &Ctx, tasks: &[StoredTask], restart_chat: Option<i64>) -> Vec<i64> {
    let mut chats: BTreeMap<i64, Vec<(UserId, Vec<TaskLinks>)>> = BTreeMap::new();
    for task in tasks {
        if let Some((chat, _)) = task.spec.origin.telegram() {
            let url = link(&task.spec.origin);
            let source = match source_url(&task.spec.source, url.clone()) {
                Some(Url::Link(source)) if !delete_links_on(ctx) && !safe(ctx, chat.chat) => Some(source),
                _ => None,
            };
            let users = chats.entry(chat.chat).or_default();
            match users.iter_mut().find(|(user, _)| *user == task.spec.owner) {
                Some((_, links)) => links.push((source, url)),
                None => users.push((task.spec.owner, vec![(source, url)])),
            }
        }
    }
    let tr = Tr::new(Arc::clone(&ctx.i18n), &*ctx.config);
    let now = ctx.clock.now();
    let notified = chats.keys().copied().collect();
    for (chat, users) in chats {
        let title = if restart_chat == Some(chat) { "restart.done" } else { "restart.other" };
        let head = restart::restarted_header(ctx, &tr, title, now);
        let mut msg = head.clone().plain("\n\n").plain(Rendered::title(tr.get("tg_keys.incomplete", &[])));
        for (user, links) in users {
            let entry = entry(ctx, &tr, user, &links).await;
            if msg.text().len() + entry.text().len() > NOTICE_BYTES {
                send(ctx, chat, &std::mem::replace(&mut msg, head.clone())).await;
            }
            msg = msg.plain(entry);
        }
        send(ctx, chat, &msg).await;
    }
    notified
}

async fn entry(ctx: &Ctx, tr: &Tr, user: UserId, links: &[TaskLinks]) -> Rendered {
    let tag = ctx.tag(tr, ctx.core.telegram_id(user).await.ok().flatten());
    let r = Rendered::new().note(tr.get("tg_done.by", &[])).plain(" ").plain(tag);
    links.iter().enumerate().fold(r, |r, (n, (source, url))| {
        let (r, message) = (r.note(format!("{}. ", n + 1)), tr.get("tg_done.message", &[]));
        let r = match url {
            Some(url) => r.link(message, url.as_str()),
            None => r.plain(message),
        };
        match source {
            Some(source) => r.about(Rendered::new().link(tr.get("tg_done.source", &[]), source.as_str())),
            None => r,
        }
    })
}

async fn send(ctx: &Ctx, chat: i64, msg: &Rendered) {
    if let Err(error) = ctx.transport.send(ChatRef { chat, thread: None }, None, msg).await {
        warn!(%error, chat, "the unfinished-tasks notice");
    }
}

#[cfg(test)]
mod tests {
    use rmlx_store::StoredTask;
    use rmlx_types::{ChatRef, Destination, EngineHint, Origin, Source, State, TaskId, TaskOptions, TaskSpec, UserId};

    use crate::client::transport::Sent;
    use crate::testing::{OWNER, harness};

    const GROUP: ChatRef = ChatRef { chat: -1_001_000_000_001, thread: None };

    fn stored(owner: UserId, message: i64) -> StoredTask {
        stored_in(owner, message, State::Downloading)
    }

    fn stored_in(owner: UserId, message: i64, state: State) -> StoredTask {
        let spec = TaskSpec {
            owner,
            origin: Origin::Telegram { chat: GROUP, message },
            source: Source::Magnet("magnet:hold".into()),
            engine: EngineHint::Auto,
            opts: TaskOptions::default(),
            dest: Destination::leech(),
        };
        StoredTask { id: TaskId(message.unsigned_abs()), spec, state, paid: 0, sent: None }
    }

    #[tokio::test(start_paused = true)]
    async fn resume_runs_the_owners_task_refuses_one_no_longer_authorized_and_the_notice_lists_both() {
        let h = harness("INC_TASK_RESUME = true\nINC_TASK_NOTIFY = true").await;
        let (owner, stranger) = (h.actor(OWNER).await.user, h.actor(555).await.user);
        let seeding = stored_in(owner, 9, State::Seeding);
        super::run(&h.ctx, vec![stored(owner, 6), stored(stranger, 8), seeding], Some((GROUP.chat, Vec::new()))).await;
        let running = h.ctx.core.list(&h.actor(OWNER).await, None, true).await.unwrap();
        assert_eq!(running.iter().map(|t| t.owner).collect::<Vec<_>>(), [owner]);
        let sent = h.fake.take();
        assert!(sent.iter().any(|s| matches!(s, Sent::Send { reply_to: Some(8), .. })), "the stranger hears why");
        let notice = sent.iter().rev().find_map(|s| match s {
            Sent::Send { at, reply_to: None, rendered } if at.chat == GROUP => Some(rendered),
            _ => None,
        });
        insta::assert_snapshot!("unfinished_notice", notice.unwrap());
    }

    #[tokio::test(start_paused = true)]
    async fn a_task_from_a_private_chat_resumes_and_one_from_an_uploaded_file_is_asked_for_again() {
        let h = harness("INC_TASK_RESUME = true").await;
        let owner = h.actor(OWNER).await.user;
        let private = ChatRef { chat: OWNER, thread: None };
        let (mut link, mut file) = (stored(owner, 6), stored(owner, 7));
        link.spec.origin = Origin::Telegram { chat: private, message: 6 };
        file.spec.origin = Origin::Telegram { chat: private, message: 7 };
        file.spec.source = Source::TorrentFile(Vec::new());
        super::run(&h.ctx, vec![link, file], None).await;
        assert_eq!(h.ctx.core.list(&h.actor(OWNER).await, None, true).await.unwrap().len(), 1);
        assert!(h.fake.take().iter().any(|s| matches!(s, Sent::Send { reply_to: Some(7), .. })));
    }

    #[tokio::test(start_paused = true)]
    async fn a_resumed_task_is_not_counted_towards_today_again() {
        let h = harness("INC_TASK_RESUME = true\nDAILY_TASK_LIMIT = 1\nAUTHORIZED_CHATS = \"-1001000000001\"").await;
        let user = h.actor(556).await.user;
        super::run(&h.ctx, vec![stored(user, 6), stored(user, 7)], None).await;
        assert_eq!(h.ctx.core.list(&h.actor(OWNER).await, None, true).await.unwrap().len(), 2);
        assert_eq!(h.ctx.core.used_today(user).await.unwrap().tasks, 0);
    }
}
