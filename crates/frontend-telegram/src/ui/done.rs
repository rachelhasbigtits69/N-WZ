//! Completion, failure and cancel messages of every task. `follow`: a task from the website or the API has no message
//! in Telegram, so its owner gets a started message in PM and the rest answers that one. `run`: sends what the last run
//! left, then follows events, also those from before a stop, remembering tasks since they leave the table first;
//! `tell`, `failed`: per event, the list of what a failed task did send before its failure; `completed`, `stop_notice`:
//! messages; `started`: PM notice; `Head`: a task's facts, which `finished` lays out as its message.
//! Under `SAFE_MODE` a group hears neither name nor links; those go to PM; `telegraph`, `bot_pm`: helpers.

mod buttons;
mod clone;
mod duplicate;
mod hosts;
mod late;
mod leech;
mod mirror;
mod stopped;
mod why;
mod youtube;

pub use why::{Whys, why_press};

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use rmlx_engine::core::tasks::{TaskInfo, TaskMode};
use rmlx_types::{
    ChatRef, Destination, Event, Link, OptionValue, Origin, Role, Settings, State, TaskId, TgTarget, Uploaded, UserId,
    excepted,
};
use tokio::sync::broadcast::Receiver;
use tokio::sync::broadcast::error::{RecvError, TryRecvError};
use tokio_util::sync::CancellationToken;
use tracing::warn;

use crate::client::telegraph::Telegraph;
use crate::client::transport::MessageRef;
use crate::dispatch::handler::{Ctx, HandlerError};
use crate::settings::text_setting;
use crate::ui::format::{decimal, size, time};
use crate::ui::render::{Rendered, Tr};
use crate::ui::started;
use crate::ui::status::{chosen, input, kind, link, output, stage};
use crate::ui::unfinished::{on, safe};

struct Seen {
    info: TaskInfo,
    notice: Option<MessageRef>,
}

pub async fn run(ctx: &Ctx, mut events: Receiver<Arc<Event>>, stop: &CancellationToken) {
    late::resume(ctx).await;
    let telegraph = telegraph(ctx);
    let mut tasks: HashMap<TaskId, Seen> = HashMap::new();
    loop {
        let event = tokio::select! {
            () = stop.cancelled() => match events.try_recv() {
                Ok(event) => event,
                Err(TryRecvError::Lagged(_)) => continue,
                Err(_) => return,
            },
            event = events.recv() => match event {
                Ok(event) => event,
                Err(RecvError::Lagged(missed)) => {
                    warn!(missed, "task-end events missed");
                    continue;
                }
                Err(RecvError::Closed) => return,
            },
        };
        if let Event::TaskUploaded { task: id, .. }
        | Event::TaskPartSent { task: id, .. }
        | Event::TaskDone { task: id, .. }
        | Event::TaskCancelled(id)
        | Event::TaskFailed { task: id, .. } = &*event
            && !tasks.contains_key(id)
            && let Some(info) = ctx.core.task(*id).or_else(|| ctx.core.ended(*id))
            && let Some(info) = follow(ctx, info).await
        {
            tasks.insert(*id, Seen { info, notice: None });
        }
        let ended = match &*event {
            Event::TaskUploaded { task, .. } => tasks.get(task).filter(|s| s.info.opts.seed.is_none()),
            Event::TaskCancelled(task) | Event::TaskFailed { task, .. } => tasks.get(task),
            _ => None,
        }
        .map(|seen| Box::new(seen.info.clone()));
        if let Err(error) = tell(ctx, telegraph.as_ref(), &mut tasks, &event).await {
            warn!(%error, "a task's message wasn't sent");
        }
        if let Some(info) = ended {
            Box::pin(started::delete_links(ctx, &info)).await;
        }
    }
}

async fn tell(
    ctx: &Ctx,
    telegraph: Option<&Telegraph>,
    tasks: &mut HashMap<TaskId, Seen>,
    event: &Event,
) -> Result<(), HandlerError> {
    match event {
        Event::TaskAdded(id) => {
            if let Some(info) = ctx.core.task(*id)
                && let Some(info) = follow(ctx, info).await
            {
                let notice = started(ctx, &info).await;
                tasks.insert(*id, Seen { info, notice });
            }
            Ok(())
        }
        Event::TaskChanged(id) => {
            if let Some(info) = ctx.core.task(*id) {
                match tasks.get_mut(id) {
                    Some(seen) => seen.info = TaskInfo { origin: seen.info.origin.clone(), ..info },
                    None if info.origin.telegram().is_some() => drop(tasks.insert(*id, Seen { info, notice: None })),
                    None => {}
                }
            }
            Ok(())
        }
        Event::TaskUploaded { task, uploaded, name, size } => match tasks.get_mut(task) {
            Some(seen) => {
                let shown = completed(ctx, &seen.info, uploaded, (name, "tg_done.finished"), *size).await;
                if let Some(notice) =
                    seen.notice.take().filter(|_| !started::delete_links_on(ctx) || on(ctx, "CLEAN_LOG_MSG"))
                    && let Err(error) = ctx.transport.delete(notice).await
                {
                    warn!(%error, "the Task Started notice wasn't deleted");
                }
                shown
            }
            None => Ok(()),
        },
        Event::TaskPartSent { task, uploaded, name, size } => match tasks.get(task) {
            Some(seen) => completed(ctx, &seen.info, uploaded, (name, "tg_done.part"), *size).await,
            None => Ok(()),
        },
        Event::TaskDone { task, seeding_stopped, .. } => match (tasks.remove(task), seeding_stopped) {
            (Some(seen), Some(stats)) => {
                let tr = ctx.tr(seen.info.owner).await;
                let ratio = decimal(f64::from(stats.ratio_milli) / 1000.0, 3);
                let seeded = time(stats.seeding_secs);
                let word = tr.get("tg_done.seeding_over", &[]);
                let rows = vec![row(&tr, "ratio", ratio), row(&tr, "seeded", seeded)];
                notice(ctx, &seen.info, |head| head.finished(&tr, &word, &word, rows)).await
            }
            _ => Ok(()),
        },
        Event::TaskCancelled(id) => match tasks.remove(id) {
            Some(seen) if seen.info.dest == Destination::YouTube && seen.info.state == State::Uploading => {
                let tr = ctx.tr(seen.info.owner).await;
                stop_notice(ctx, &seen.info, "UP", tr.get("tg_youtube.cancelled", &[])).await
            }
            Some(seen) => {
                let why = ctx.tr(seen.info.owner).await.get("tg_status.stopped.cancelled", &[]);
                stop_notice(ctx, &seen.info, stage(seen.info.state), why).await
            }
            None => Ok(()),
        },
        Event::TaskFailed { task, key, args: raw, links, state } => match tasks.remove(task) {
            Some(Seen { info, .. }) => failed(ctx, telegraph, &info, (key, raw), links, *state).await,
            None => Ok(()),
        },
        _ => Ok(()),
    }
}

async fn failed(
    ctx: &Ctx,
    telegraph: Option<&Telegraph>,
    info: &TaskInfo,
    (key, raw): (&str, &[(String, String)]),
    links: &[Link],
    state: State,
) -> Result<(), HandlerError> {
    let tr = ctx.tr(info.owner).await;
    let hidden: Vec<(String, String)>;
    let raw = if info.origin.telegram().is_some_and(|(chat, _)| safe(ctx, chat.chat)) {
        hidden = raw.iter().map(|(k, v)| (k.clone(), buttons::hide(info, v))).collect();
        &hidden[..]
    } else {
        raw
    };
    let args: Vec<(&str, &str)> = raw.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    if !links.is_empty() {
        duplicate::refuse(ctx, telegraph, info, &tr, links).await
    } else if key == "pipeline.merge_waiting" {
        stop_notice(ctx, info, "", tr.get(key, &args)).await
    } else if matches!(state, State::QueuedUpload | State::Uploading) {
        stop_notice(ctx, info, stage(state), tr.get(key, &args)).await
    } else if let Some((name, limit)) = breached(key, &args) {
        stop_notice(ctx, info, stage(state), limit_text(&tr, name, limit)).await
    } else {
        why::failed(ctx, info, key, raw, (stage(state), tr.get(key, &args))).await
    }
}

async fn follow(ctx: &Ctx, task: TaskInfo) -> Option<TaskInfo> {
    if task.origin.telegram().is_some() {
        return Some(task);
    }
    let chat = pm(ctx.core.telegram_id(task.owner).await.ok().flatten()?);
    let sent = ctx.transport.send(chat, None, &started::message(ctx, &task).await).await;
    let at = sent.inspect_err(|error| warn!(%error, "a web task's started message")).ok()?;
    Some(TaskInfo { origin: Origin::Telegram { chat, message: at.id }, ..task })
}

pub(crate) fn telegraph(ctx: &Ctx) -> Option<Telegraph> {
    let http = rmlx_net::Client::guarded(Role::User, false).inspect_err(|e| warn!(error = %e, "telegraph")).ok()?;
    let author = |key: &str, default: &str| text_setting(&*ctx.config, key).unwrap_or_else(|| default.into());
    Some(Telegraph::new(
        http,
        "https://api.graph.org",
        author("AUTHOR_NAME", "RMLX"),
        author("AUTHOR_URL", "https://t.me/WZMLX_Updates"),
    ))
}

async fn bot_pm(ctx: &Ctx, owner: UserId) -> bool {
    let on = |s: &dyn Settings| matches!(s.get("BOT_PM"), Some(OptionValue::Bool(true)));
    on(&*ctx.config) || ctx.config.user(owner).await.is_ok_and(|s| on(&s))
}

const fn pm(telegram: i64) -> ChatRef {
    ChatRef { chat: telegram, thread: None }
}

async fn started(ctx: &Ctx, task: &TaskInfo) -> Option<MessageRef> {
    let command = link(&task.origin)?;
    let safe = task.origin.telegram().is_some_and(|(chat, _)| safe(ctx, chat.chat));
    if !safe && !bot_pm(ctx, task.owner).await {
        return None;
    }
    let telegram = ctx.core.telegram_id(task.owner).await.ok().flatten()?;
    let rendered = stopped::started(&ctx.tr(task.owner).await, &command);
    ctx.transport.send(pm(telegram), None, &rendered).await.inspect_err(|e| warn!(error = %e, "Task Started")).ok()
}

#[derive(Debug, Clone)]
pub(super) struct Head {
    pub name: String,
    pub size: u64,
    pub taken: u64,
    pub kind: String,
    pub input: String,
    pub output: String,
    pub engine: String,
    pub by: Option<i64>,
    pub tag: Rendered,
}

impl Head {
    async fn new(ctx: &Ctx, task: &TaskInfo, tr: &Tr, name: &str, size: u64) -> Self {
        let by = ctx.core.telegram_id(task.owner).await.ok().flatten();
        Self {
            name: name.into(),
            size,
            taken: ctx.clock.now().duration_since(task.added).unwrap_or_default().as_secs(),
            kind: kind(tr, task),
            input: input(tr, task),
            output: output(tr, task),
            engine: chosen(tr, task),
            by,
            tag: ctx.tag(tr, by),
        }
    }

    fn finished(&self, tr: &Tr, word: &str, status: &str, more: Vec<(String, Rendered)>) -> Rendered {
        let bold = |text: &str| Rendered::new().bold(text);
        let top = [
            ("status.row.name", bold(&self.name), !self.name.is_empty()),
            ("status.row.status", bold(status), true),
            ("status.row.size", bold(&size(self.size)), self.size > 0),
            ("status.row.user", Rendered::new().bold(self.tag.clone()), true),
        ];
        let after = [
            ("done.in", Rendered::from(self.input.as_str()), !self.input.is_empty()),
            ("done.out", self.output.as_str().into(), !self.output.is_empty()),
            ("status.row.engine", Rendered::new().italic(self.engine.as_str()), !self.engine.is_empty()),
            ("status.row.user_id", Rendered::new().code(self.by.unwrap_or_default().to_string()), self.by.is_some()),
        ];
        let named =
            |(key, value, shown): (&str, Rendered, bool)| shown.then(|| (tr.get(&format!("tg_{key}"), &[]), value));
        let inside = [row(tr, "time", time(self.taken))].into_iter().chain(more);
        Rendered::title(self.kind.as_str())
            .about(word)
            .rows(top.into_iter().filter_map(named))
            .fields(inside.chain(after.into_iter().filter_map(named)))
    }
}

fn row(tr: &Tr, key: &str, value: impl Into<Rendered>) -> (String, Rendered) {
    (tr.get(&format!("tg_done.{key}"), &[]), value.into())
}

async fn completed(
    ctx: &Ctx,
    task: &TaskInfo,
    up: &Uploaded,
    (name, word): (&str, &str),
    size: u64,
) -> Result<(), HandlerError> {
    let Some((chat, message)) = task.origin.telegram() else { return Ok(()) };
    let tr = ctx.tr(task.owner).await;
    let head = Head::new(ctx, task, &tr, name, size).await;
    let safe = safe(ctx, chat.chat);
    let to_pm = if safe || bot_pm(ctx, task.owner).await { head.by.map(pm) } else { None };
    let super_chat = link(&task.origin).is_some();
    let public = if safe { Head { name: String::new(), ..head.clone() } } else { head.clone() };
    let word = tr.get(word, &[]);
    let buttons = buttons::of(ctx, &tr, task);
    let group = if safe { &buttons.extra } else { &buttons.all };
    if task.mode == TaskMode::Leech {
        let store = Box::pin(leech::store_links(ctx, up, super_chat)).await;
        let messages =
            leech::messages(&tr, (&head, &public, &word), up, safe || to_pm.is_some(), safe || super_chat, &store);
        for (n, (to, rendered)) in messages.iter().enumerate() {
            if n > 0 {
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
            let last = messages.get(n + 1).is_none_or(|(next, _)| next != to);
            let row = |row| if last { row } else { &[][..] };
            let sent = match (to, to_pm) {
                (leech::To::Pm, Some(pm)) => buttons::send(ctx, pm, None, rendered, row(&buttons.all)).await,
                (leech::To::Pm, None) if safe => continue,
                _ => buttons::send(ctx, chat, Some(message), rendered, row(group)).await,
            };
            if let Err(error) = sent {
                warn!(%error, "a completion message wasn't sent; the rest still go");
            }
        }
        return Ok(());
    }
    let show_cloud = !matches!(ctx.config.get("SHOW_CLOUD_LINK"), Some(OptionValue::Bool(false)));
    let hosts_up;
    let up = if matches!(task.dest, Destination::Hosts(_)) {
        hosts_up = hosts::scrubbed(ctx, task.owner, up).await;
        &hosts_up
    } else {
        up
    };
    let excepted = excepted(&*ctx.config, chat.chat);
    if task.dest == Destination::YouTube {
        return youtube::send(ctx, &tr, (&head, &public), up, (chat, message), (safe, excepted)).await;
    }
    let by_dest = |pm_sent: bool| match &task.dest {
        Destination::Hosts(_) => hosts::render(&tr, &head, up, show_cloud, pm_sent),
        Destination::TgClone { .. } => clone::render(&tr, &head, up, show_cloud, pm_sent),
        _ => mirror::render(&tr, &head, up, show_cloud, pm_sent),
    };
    let copy = by_dest(false);
    let mut pm_sent = false;
    if let Some(pm) = to_pm.filter(|_| safe || super_chat) {
        let sent = buttons::send(ctx, pm, None, &copy, &buttons.all).await;
        pm_sent = sent.inspect_err(|e| warn!(error = %e, "PM copy")).is_ok();
    }
    for log in mirror_logs(&*ctx.config).into_iter().filter(|_| !excepted) {
        if let Err(error) = buttons::send(ctx, log, None, &copy, &buttons.all).await {
            warn!(%error, "MIRROR_LOG_ID copy");
        }
    }
    let told = if safe {
        let told = public.finished(&tr, &word, &word, Vec::new());
        if pm_sent { told.remark(tr.get("tg_done.links_sent", &[])) } else { told }
    } else {
        by_dest(pm_sent)
    };
    buttons::send(ctx, chat, Some(message), &told, group).await?;
    Ok(())
}

fn mirror_logs(settings: &dyn Settings) -> Vec<ChatRef> {
    let text = match settings.get("MIRROR_LOG_ID") {
        Some(OptionValue::Int(id)) => id.to_string(),
        Some(OptionValue::Str(ids)) => ids,
        _ => return Vec::new(),
    };
    let chat = |id: &str| match TgTarget::parse(id) {
        TgTarget::Chat(chat) => Some(chat),
        _ => None,
    };
    text.split([' ', ',', '\n']).filter(|id| !id.is_empty()).filter_map(chat).collect()
}

fn breached<'a>(key: &str, args: &[(&str, &'a str)]) -> Option<(&'a str, u64)> {
    let arg = |name| args.iter().find(|(k, _)| *k == name).map(|(_, v)| *v);
    (key == "gate.size_limit").then_some(())?;
    Some((arg("name")?, arg("bytes")?.parse().ok()?))
}

pub(crate) fn limit_text(tr: &Tr, name: &str, limit: u64) -> String {
    let name = tr.get("gate.breached.limit", &[("name", name)]);
    tr.get("tg_status.stopped.limit", &[("limit", &name), ("size", &size(limit))])
}

async fn stop_notice(ctx: &Ctx, task: &TaskInfo, stage: &str, why: String) -> Result<(), HandlerError> {
    let tr = ctx.tr(task.owner).await;
    notice(ctx, task, |head| stopped::render(&tr, head, stage, why)).await
}

async fn stopped_head(ctx: &Ctx, task: &TaskInfo) -> Head {
    let tr = ctx.tr(task.owner).await;
    let head = Head::new(ctx, task, &tr, &task.name, task.progress.total).await;
    let hidden = task.origin.telegram().is_some_and(|(chat, _)| safe(ctx, chat.chat));
    if hidden { Head { name: String::new(), ..head } } else { head }
}

async fn notice(ctx: &Ctx, task: &TaskInfo, text: impl FnOnce(&Head) -> Rendered) -> Result<(), HandlerError> {
    let Some((chat, message)) = task.origin.telegram() else { return Ok(()) };
    late::send(ctx, chat, Some(message), &text(&stopped_head(ctx, task).await)).await?;
    Ok(())
}

#[cfg(test)]
mod tests;
