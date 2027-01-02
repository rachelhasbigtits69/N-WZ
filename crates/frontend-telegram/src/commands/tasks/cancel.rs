//! `/c_<id>`, `/cancel`, `/cancelall` and `/forcestart`; the core decides who may cancel. `cancel`: by id or reply;
//! `stop_multi`, `multi_press`: a multi's tag, stopped only by its owner or a sudo user; `visible`, `sudo`, `task_of`:
//! lookup and rights; `may_stop`: who a Cancel button asks; `no_task`: the answer to a wrong number; `cancel_all`,
//! `menu`, `cancel_all_press`: the menu of states that have tasks, for own or everyone's; `force_start`, `force`:
//! forces download, upload or both.

use std::sync::{Arc, PoisonError};
use std::time::Duration;

use rmlx_engine::core::CoreError;
use rmlx_engine::core::tasks::TaskInfo;
use rmlx_engine::runtime::queue::Stage;
use rmlx_types::{Actor, ChatRef, Role, State, TaskId};
use tracing::warn;

use crate::client::transport::Message;
use crate::dispatch::callback::{CallbackError, Menu};
use crate::dispatch::handler::{Call, Ctx, Handled, HandlerError, Press};
use crate::settings::suffix;
use crate::ui::menu::{self, close_button, grid};
use crate::ui::render::{Button, ButtonStyle, Rendered, Tr};
use crate::ui::status::{FILTERS, code as code_of, shown, state};

pub fn cancel(ctx: Arc<Ctx>, call: Call) -> Handled {
    Box::pin(async move {
        let (actor, chat) = (call.actor, call.message.at.chat);
        ctx.core.list(&actor, Some(chat), false).await?;
        let arg = call.args.split_whitespace().next().unwrap_or_default();
        if let Some(stopped) = stop_multi(&ctx, &actor, chat, arg).await {
            let key = if stopped { "tg_tasks.multi_stopped" } else { "tg.press.not_yours" };
            ctx.reply(&call.message, &Rendered::from(call.tr.get(key, &[]))).await?;
            return Ok(());
        }
        let id = if arg.is_empty() {
            let Some(reply) = &call.message.reply else {
                let suffix = suffix(&ctx);
                let t = |key: &str| call.tr.get(&format!("tg_status.cancel.{key}"), &[("suffix", &suffix)]);
                let usage = Rendered::title(t("title")).note(t("how")).example(t("example"));
                ctx.reply(&call.message, &usage).await?;
                return Ok(());
            };
            match task_of(&ctx, actor, chat, reply).await? {
                Some(task) => task.id,
                None => {
                    ctx.reply(&call.message, &Rendered::from(call.tr.get("tg_status.cancel.not_active", &[]))).await?;
                    return Ok(());
                }
            }
        } else {
            match arg.parse() {
                Ok(id) => TaskId(id),
                Err(_) => return not_found(&ctx, &call, arg).await,
            }
        };
        match ctx.core.cancel(&actor, Some(chat), id).await {
            Err(CoreError::NoTask) => not_found(&ctx, &call, arg).await,
            done => Ok(done?),
        }
    })
}

async fn stop_multi(ctx: &Ctx, actor: &Actor, chat: ChatRef, tag: &str) -> Option<bool> {
    let owner = ctx.multi.lock().unwrap_or_else(PoisonError::into_inner).get(tag).copied()?;
    let may = owner == actor.user || sudo(ctx, actor, chat).await;
    if may {
        ctx.multi.lock().unwrap_or_else(PoisonError::into_inner).remove(tag);
    }
    Some(may)
}

pub fn multi_press(ctx: Arc<Ctx>, press: Press) -> Handled {
    Box::pin(async move {
        if press.data.action() != "stop" {
            return Err(CallbackError::Malformed.into());
        }
        let key = match stop_multi(&ctx, &press.actor, press.callback.message.chat, press.data.args()).await {
            Some(true) => "tg_tasks.multi_stopped_alert",
            Some(false) => "tg.press.not_yours",
            None => "tg_tasks.multi_finished",
        };
        ctx.transport.answer(press.callback.id, &Rendered::from(press.tr.get(key, &[])), true).await?;
        Ok(())
    })
}

async fn not_found(ctx: &Ctx, call: &Call, gid: &str) -> Result<(), HandlerError> {
    let sent = ctx.reply(&call.message, &no_task(ctx, &call.tr, gid)).await?;
    ctx.fade([call.message.at, sent], 0);
    Ok(())
}

pub(super) fn no_task(ctx: &Ctx, tr: &Tr, gid: &str) -> Rendered {
    let look = tr.get("tg_status.cancel.look", &[("suffix", &suffix(ctx))]);
    Rendered::from(tr.get("tg_status.cancel.not_found", &[])).plain(" ").code(gid).note(look)
}

async fn visible(ctx: &Ctx, actor: Actor, chat: ChatRef) -> Result<Vec<TaskInfo>, HandlerError> {
    Ok(ctx.core.list(&actor, Some(chat), true).await?)
}

async fn sudo(ctx: &Ctx, actor: &Actor, chat: ChatRef) -> bool {
    ctx.core.has_role(actor, Some(chat), Role::Sudo).await
}

pub(super) async fn may_stop(ctx: &Ctx, actor: &Actor, chat: ChatRef, task: &TaskInfo) -> bool {
    task.owner == actor.user || sudo(ctx, actor, chat).await
}

pub(super) async fn force(
    ctx: &Ctx,
    actor: &Actor,
    chat: ChatRef,
    id: TaskId,
    only: Option<Stage>,
) -> Result<&'static str, CoreError> {
    let state = ctx.core.task(id).map(|task| task.state);
    ctx.core.force_start(actor, Some(chat), id, only).await?;
    Ok(match (only, state) {
        (Some(Stage::Upload) | None, Some(State::QueuedUpload)) => "up_started",
        (Some(Stage::Upload), _) => "up_enabled",
        (Some(Stage::Download), Some(State::QueuedDownload)) => "dl_started",
        (Some(Stage::Download), _) => "dl_not_queued",
        (None, Some(State::QueuedDownload)) => "both_started",
        (None, _) => "not_queued",
    })
}

pub(crate) async fn task_of(
    ctx: &Ctx,
    actor: Actor,
    chat: ChatRef,
    reply: &Message,
) -> Result<Option<TaskInfo>, HandlerError> {
    Ok(visible(ctx, actor, chat).await?.into_iter().find(|t| {
        t.origin.telegram().is_some_and(|(chat, message)| chat.chat == reply.at.chat.chat && message == reply.at.id)
    }))
}

pub fn cancel_all(ctx: Arc<Ctx>, call: Call) -> Handled {
    Box::pin(async move {
        let (actor, at) = (call.actor, call.message.at);
        let sudo = sudo(&ctx, &actor, at.chat).await;
        if ctx.core.list(&actor, Some(at.chat), sudo).await?.is_empty() {
            ctx.reply(&call.message, &Rendered::from(call.tr.get("tg_status.cancelall.none", &[]))).await?;
            return Ok(());
        }
        let tasks = ctx.core.list(&actor, Some(at.chat), false).await?;
        let menu = menu(&call.tr, &tasks, sudo, Mine::Yes);
        let sent = ctx.reply(&call.message, &menu).await?;
        let expires = ctx.clock.now() + MENU_LIFE;
        ctx.menus.open(sent.chat.chat, sent.id, Menu { area: "cancelall", owner: Some(actor.user), expires });
        tokio::spawn(async move {
            tokio::time::sleep(MENU_LIFE).await;
            ctx.menus.close(sent.chat.chat, sent.id);
            for message in [at, sent] {
                if let Err(error) = ctx.transport.delete(message).await {
                    warn!(%error, "the /cancelall menu wasn't deleted");
                }
            }
        });
        Ok(())
    })
}

const MENU_LIFE: Duration = Duration::from_secs(90);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mine {
    Yes,
    No,
}

impl Mine {
    const fn arg(self) -> &'static str {
        match self {
            Self::Yes => "m",
            Self::No => "a",
        }
    }
}

fn button(text: String, action: &str, args: &str) -> Option<Button> {
    menu::button(text, "cancelall", action, args)
}

fn menu(tr: &Tr, tasks: &[TaskInfo], sudo: bool, mine: Mine) -> Rendered {
    let t = |key: &str| tr.get(&format!("tg_status.cancelall.{key}"), &[]);
    let used = FILTERS.into_iter().skip(1).filter(|code| tasks.iter().any(|task| shown(code_of(task), code)));
    let states = used.chain(FILTERS.into_iter().take(usize::from(!tasks.is_empty())));
    let states = states.filter_map(|code| button(state(tr, code), "ms", &format!("{code}:{}", mine.arg())));
    let r = Rendered::title(t("title")).about(t(if mine == Mine::Yes { "mine" } else { "all" }));
    let r = if tasks.is_empty() { r.note(t("none")) } else { r };
    let r = grid(r, states.collect(), 2);
    let other = match mine {
        _ if !sudo => None,
        Mine::Yes => button(t("bot"), "bot", "a"),
        Mine::No => button(t("user"), "user", "m"),
    };
    r.row(other.into_iter().chain(close_button(tr, "cancelall")))
}

pub fn cancel_all_press(ctx: Arc<Ctx>, press: Press) -> Handled {
    Box::pin(async move {
        let (actor, at, tr) = (press.actor, press.callback.message, &press.tr);
        let sudo = sudo(&ctx, &actor, at.chat).await;
        let mut args = press.data.args().split(':');
        let (first, second) = (args.next().unwrap_or_default(), args.next().unwrap_or_default());
        let mine = |arg: &str| if arg == "a" && sudo { Mine::No } else { Mine::Yes };
        match press.data.action() {
            "close" => {
                ctx.menus.close(at.chat.chat, at.id);
                let command =
                    ctx.transport.messages(at.chat.chat, &[at.id]).await?.pop().flatten().and_then(|m| m.reply);
                for message in command.map(|m| m.at).into_iter().chain([at]) {
                    if let Err(error) = ctx.transport.delete(message).await {
                        warn!(%error, "the /cancelall menu wasn't deleted");
                    }
                }
            }
            "back" | "bot" | "user" => {
                let tasks = ctx.core.list(&actor, Some(at.chat), mine(first) == Mine::No).await?;
                ctx.transport.edit(at, &menu(tr, &tasks, sudo, mine(first))).await?;
            }
            "ms" => {
                let Some(code) = FILTERS.into_iter().find(|code| *code == first) else {
                    return Err(CallbackError::Malformed.into());
                };
                let t = |key: &str| tr.get(&format!("tg_status.cancelall.{key}"), &[("status", &state(tr, code))]);
                let yes = button(t("yes"), "yes", &format!("{code}:{second}")).map(|b| b.styled(ButtonStyle::Danger));
                let r = Rendered::title(t("title")).about(t(if mine(second) == Mine::Yes { "mine" } else { "all" }));
                let back = button(tr.get("menu.back", &[]), "back", second);
                let r = r.note(t("sure")).row(yes).row(back.into_iter().chain(close_button(tr, "cancelall")));
                ctx.transport.edit(at, &r).await?;
            }
            "yes" => {
                let Some(code) = FILTERS.into_iter().find(|code| *code == first) else {
                    return Err(CallbackError::Malformed.into());
                };
                let tasks = ctx.core.list(&actor, Some(at.chat), mine(second) == Mine::No).await?;
                let mut left = Vec::new();
                for task in &tasks {
                    let chosen = shown(code_of(task), code);
                    if !chosen || ctx.core.cancel(&actor, Some(at.chat), task.id).await.is_err() {
                        left.push(task.clone());
                    }
                }
                ctx.transport.edit(at, &menu(tr, &left, sudo, mine(second))).await?;
                if left.len() == tasks.len() {
                    let text = tr.get("tg_status.cancelall.no_match", &[("status", &state(tr, code))]);
                    ctx.transport.send(at.chat, None, &Rendered::from(text)).await?;
                }
            }
            _ => {}
        }
        ctx.transport.answer(press.callback.id, &Rendered::new(), false).await?;
        Ok(())
    })
}

pub fn force_start(ctx: Arc<Ctx>, call: Call) -> Handled {
    Box::pin(async move {
        let (actor, chat) = (call.actor, call.message.at.chat);
        ctx.core.list(&actor, Some(chat), false).await?;
        let mut words = call.args.split_whitespace();
        let mut gid = words.next();
        let only = match gid {
            Some("fd") => Some(Stage::Download),
            Some("fu") => Some(Stage::Upload),
            _ => None,
        };
        if only.is_some() {
            gid = words.next();
        }
        let id = match gid {
            Some(gid) => {
                let Ok(id) = gid.parse().map(TaskId) else { return not_found(&ctx, &call, gid).await };
                id
            }
            None => {
                let Some(reply) = &call.message.reply else {
                    let suffix = suffix(&ctx);
                    let t = |key: &str| call.tr.get(&format!("tg_status.forcestart.{key}"), &[("suffix", &suffix)]);
                    let ways = [("both", " 12"), ("download", " fd 12"), ("upload", " fu 12")];
                    let ways = ways.map(|(key, args)| (t(key), Rendered::new().code(format!("/fs{suffix}{args}"))));
                    let usage = Rendered::title(t("title")).about(t("about")).note(t("how")).fields(ways);
                    ctx.reply(&call.message, &usage).await?;
                    return Ok(());
                };
                let Some(task) = task_of(&ctx, actor, chat, reply).await? else {
                    ctx.reply(&call.message, &Rendered::from(call.tr.get("tg_status.cancel.not_active", &[]))).await?;
                    return Ok(());
                };
                task.id
            }
        };
        let key = match force(&ctx, &actor, chat, id, only).await {
            Err(CoreError::NoTask) => return not_found(&ctx, &call, &id.0.to_string()).await,
            key => key?,
        };
        ctx.reply(&call.message, &Rendered::from(call.tr.get(&format!("tg_status.forcestart.{key}"), &[]))).await?;
        Ok(())
    })
}

#[cfg(test)]
mod tests;
