//! The task-started message and `DELETE_LINKS` cleanup. `run`: follows core events; `log_started`: the log chat notice,
//! not for `EXCEP_CHATS`, deleted at the task's end by `CLEAN_LOG_MSG`; `message`, `started`: its text; `source_url`:
//! the shown link, never a Hydra API key; `without_credentials`: masks a link's user and password; `delete_links`:
//! removes the command and replied message after the task's end message.

use std::collections::HashMap;
use std::sync::Arc;

use rmlx_engine::core::tasks::TaskInfo;
use rmlx_types::{ChatRef, Event, OptionValue, Origin, Settings, Source, TaskId, excepted};
use tokio::sync::broadcast::Receiver;
use tokio::sync::broadcast::error::RecvError;
use tokio_util::sync::CancellationToken;
use tracing::warn;

use crate::client::transport::MessageRef;
use crate::dispatch::handler::Ctx;
use crate::settings::text_setting;
use crate::ui::render::{Rendered, Tr};
use crate::ui::status::{chosen, input, kind, link, output};
use crate::ui::unfinished::on;

pub async fn run(ctx: &Arc<Ctx>, events: Receiver<Arc<Event>>, stop: &CancellationToken) {
    Box::pin(listen(ctx, events, stop)).await;
}

async fn listen(ctx: &Ctx, mut events: Receiver<Arc<Event>>, stop: &CancellationToken) {
    let mut sent: HashMap<TaskId, MessageRef> = HashMap::new();
    loop {
        let event = tokio::select! {
            () = stop.cancelled() => return,
            event = events.recv() => match event {
                Ok(event) => event,
                Err(RecvError::Lagged(_)) => continue,
                Err(RecvError::Closed) => return,
            },
        };
        match &*event {
            Event::TaskAdded(id) => {
                if let Some(log) = log_chat(ctx)
                    && let Some(at) = Box::pin(log_started(ctx, *id, log)).await
                {
                    sent.insert(*id, at);
                }
            }
            Event::TaskDone { task: id, .. } | Event::TaskCancelled(id) | Event::TaskFailed { task: id, .. } => {
                if let Some(at) = sent.remove(id).filter(|_| on(ctx, "CLEAN_LOG_MSG"))
                    && let Err(error) = ctx.transport.delete(at).await
                {
                    warn!(%error, "CLEAN_LOG_MSG");
                }
            }
            _ => {}
        }
    }
}

async fn log_started(ctx: &Ctx, id: TaskId, log: ChatRef) -> Option<MessageRef> {
    let task = ctx.core.task(id).or_else(|| ctx.core.ended(id))?;
    if task.origin.telegram().is_some_and(|(chat, _)| excepted(&*ctx.config, chat.chat)) {
        return None;
    }
    let sent = ctx.transport.send(log, None, &message(ctx, &task).await).await;
    sent.inspect_err(|error| warn!(%error, "LINKS_LOG_ID's Started message")).ok()
}

pub(crate) async fn message(ctx: &Ctx, task: &TaskInfo) -> Rendered {
    let tr = ctx.tr(task.owner).await;
    let by = ctx.core.telegram_id(task.owner).await.ok().flatten();
    let zone = text_setting(&*ctx.config, "TIMEZONE").unwrap_or_else(|| "UTC".into());
    let added = rmlx_engine::clock::local(task.added, &zone).strftime("%d/%m/%y, %I:%M:%S %p").to_string();
    started(&tr, task, (by, ctx.tag(&tr, by)), &added)
}

fn log_chat(ctx: &Ctx) -> Option<ChatRef> {
    match ctx.config.get("LINKS_LOG_ID")? {
        OptionValue::Int(chat) if chat != 0 => Some(ChatRef { chat, thread: None }),
        _ => None,
    }
}

fn started(tr: &Tr, task: &TaskInfo, (by, tag): (Option<i64>, Rendered), added: &str) -> Rendered {
    let t = |key: &str| tr.get(&format!("tg_done.{key}"), &[]);
    let engine = chosen(tr, task);
    let command = link(&task.origin);
    let source = match source_url(&task.source, command.clone()) {
        Some(Url::Link(url)) => Rendered::new().link(input(tr, task), url),
        Some(Url::Text(text)) => Rendered::new().code(text),
        None if task.name.is_empty() => t("source_private").into(),
        None => Rendered::new().code(task.name.as_str()),
    };
    let row = |key: &str| tr.get(&format!("tg_status.row.{key}"), &[]);
    let message = command.map(|url| (t("message"), Rendered::new().link(t("see_message"), url)));
    let top = [(t("source"), source), (row("user"), Rendered::new().bold(tag))].into_iter().chain(message);
    let mut inside =
        vec![(t("at"), added.into()), (t("in"), input(tr, task).into()), (t("out"), output(tr, task).into())];
    if !engine.is_empty() {
        inside.push((row("engine"), Rendered::new().italic(engine)));
    }
    inside.extend(by.map(|id| (row("user_id"), Rendered::new().code(id.to_string()))));
    Rendered::title(kind(tr, task)).about(t("started_word")).rows(top).fields(inside)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Url {
    Link(String),
    Text(String),
}

pub(crate) fn source_url(source: &Source, command: Option<String>) -> Option<Url> {
    let text = match source {
        Source::Url(url) => {
            let url = url.expose();
            if let Some((_, id)) = url.split_once("/getnzb/api/") {
                let id = id.split('?').next().unwrap_or_default();
                let shown = if id.is_empty() { "NZB Link".to_owned() } else { format!("NZB: {id}") };
                return Some(Url::Text(shown));
            }
            url.to_owned()
        }
        Source::MegaLink(url) => url.expose().to_owned(),
        Source::Magnet(magnet) => magnet.clone(),
        Source::RclonePath(path) | Source::GDriveId(path) => path.clone(),
        Source::TgPublic { username, message, .. } => format!("https://t.me/{username}/{message}"),
        Source::TgMessage { chat, message, .. } => {
            return link(&Origin::Telegram { chat: *chat, message: *message }).or(command).map(Url::Link);
        }
        _ => return command.map(Url::Link),
    };
    if let Some(masked) = without_credentials(&text) {
        return Some(Url::Text(masked));
    }
    Some(Url::Link(if text.starts_with("http") { text } else { format!("https://t.me/share/url?url={text}") }))
}

fn without_credentials(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once("://")?;
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let (_, host) = authority.rsplit_once('@')?;
    Some(format!("{scheme}://***@{host}{}", &rest[authority.len()..]))
}

pub(crate) async fn delete_links(ctx: &Ctx, task: &TaskInfo) {
    let Some((chat, message)) = task.origin.telegram() else { return };
    if !delete_links_on(ctx) {
        return;
    }
    let reply = match ctx.transport.messages(chat.chat, &[message]).await {
        Ok(found) => found.into_iter().flatten().next().and_then(|m| m.reply).map(|r| r.at),
        Err(_) => None,
    };
    for at in std::iter::once(MessageRef { chat, id: message }).chain(reply) {
        if let Err(error) = ctx.transport.delete(at).await {
            warn!(%error, "DELETE_LINKS");
        }
    }
}

pub(crate) fn delete_links_on(ctx: &Ctx) -> bool {
    ctx.config.get("DELETE_LINKS") == Some(OptionValue::Bool(true))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use rmlx_types::{ChatRef, Secret, Source};
    use tokio_util::sync::CancellationToken;

    use crate::client::transport::{Message, MessageRef, Sent};
    use crate::testing::{OWNER, harness, submit};

    const GROUP: ChatRef = ChatRef { chat: -1_001_000_000_001, thread: None };

    #[test]
    fn a_hydra_link_shows_only_its_nzb_id() {
        let url = |s: &str| Source::Url(Secret::new(s));
        let hydra = url("http://127.0.0.1:5075/getnzb/api/12ab?apikey=secret");
        assert_eq!(super::source_url(&hydra, None), Some(super::Url::Text("NZB: 12ab".into())));
        let bare = url("http://127.0.0.1:5075/getnzb/api/?apikey=secret");
        assert_eq!(super::source_url(&bare, None), Some(super::Url::Text("NZB Link".into())));
        assert_eq!(super::source_url(&url("https://a.b/f"), None), Some(super::Url::Link("https://a.b/f".into())));
    }

    #[tokio::test]
    async fn a_task_is_logged_at_start_and_its_links_deleted_after_its_end_notice() {
        let h = harness("LINKS_LOG_ID = -500\nDELETE_LINKS = true").await;
        let mut command = Message::new(MessageRef { chat: GROUP, id: 6 }, "/leech");
        command.reply = Some(Box::new(Message::new(MessageRef { chat: GROUP, id: 4 }, "magnet:fail")));
        h.fake.add_message(command);
        let stop = CancellationToken::new();
        let logging = tokio::spawn({
            let (ctx, events, stop) = (Arc::clone(&h.ctx), h.ctx.core.events(), stop.clone());
            async move { super::run(&ctx, events, &stop).await }
        });
        let ending = tokio::spawn({
            let (ctx, events, stop) = (Arc::clone(&h.ctx), h.ctx.core.events(), stop.clone());
            async move { crate::ui::done::run(&ctx, events, &stop).await }
        });
        submit(&h, h.actor(OWNER).await, GROUP, 6, "magnet:fail").await;
        let mut seen = Vec::new();
        while seen.iter().filter(|s| matches!(s, Sent::Delete(_))).count() < 2 {
            tokio::time::sleep(Duration::from_millis(5)).await;
            seen.extend(h.fake.take());
        }
        stop.cancel();
        logging.await.unwrap();
        ending.await.unwrap();
        let log = seen.iter().find_map(|s| match s {
            Sent::Send { at, rendered, .. } if at.chat.chat == -500 => Some(rendered),
            _ => None,
        });
        insta::assert_snapshot!("keys_started", log.unwrap());
        let deleted: Vec<_> =
            seen.iter().filter_map(|s| if let Sent::Delete(m) = s { Some(m.id) } else { None }).collect();
        assert_eq!(deleted, [6, 4]);
        let notice = seen.iter().position(|s| matches!(s, Sent::Send { reply_to: Some(6), .. }));
        let first_delete = seen.iter().position(|s| matches!(s, Sent::Delete(_)));
        assert!(notice.unwrap() < first_delete.unwrap(), "the end notice replies first");
    }
}
