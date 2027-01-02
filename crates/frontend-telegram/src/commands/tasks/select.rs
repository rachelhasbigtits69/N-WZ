//! `/select`: opens the file selection of a task. `select`: finds the task by number or reply; `choose`: pauses,
//! prompts and applies size limits, and nothing in it may return before the paused download resumes; `sel_press`: Done
//! and Cancel.

use std::sync::Arc;

use rmlx_engine::core::CoreError;
use rmlx_types::{Actor, ChatRef, PromptId, TaskId};

use super::cancel::{no_task, task_of};
use crate::dispatch::callback::CallbackError;
use crate::dispatch::handler::{Call, Ctx, Handled, HandlerError, Press};
use crate::settings::suffix;
use crate::ui::done::limit_text;
use crate::ui::live::{Key, Scope};
use crate::ui::prompt::select;
use crate::ui::render::{Rendered, Tr};

pub fn select(ctx: Arc<Ctx>, call: Call) -> Handled {
    Box::pin(async move {
        let (actor, at) = (call.actor, call.message.at);
        let gid = call.args.split_whitespace().next().unwrap_or_default();
        let id = if !gid.is_empty() {
            match gid.parse() {
                Ok(id) => TaskId(id),
                Err(_) => return not_found(&ctx, &call, gid).await,
            }
        } else if let Some(reply) = &call.message.reply {
            match task_of(&ctx, actor, at.chat, reply).await? {
                Some(task) => task.id,
                None => return say(&ctx, &call, Rendered::from(call.tr.get("tg_status.cancel.not_active", &[]))).await,
            }
        } else {
            let suffix = suffix(&ctx);
            let t = |key: &str| call.tr.get(&format!("tg_select.{key}"), &[("suffix", &suffix)]);
            let usage = Rendered::title(t("title")).note(t("how")).example(t("example")).note(t("hint"));
            return say(&ctx, &call, usage).await;
        };
        match choose(&ctx, &call.tr, &actor, (at.chat, Some(at.id)), id).await {
            Err(HandlerError::Core(CoreError::NoTask)) => not_found(&ctx, &call, gid).await,
            done => done,
        }
    })
}

pub(super) async fn choose(
    ctx: &Arc<Ctx>,
    tr: &Tr,
    actor: &Actor,
    (chat, reply): (ChatRef, Option<i64>),
    id: TaskId,
) -> Result<(), HandlerError> {
    let paused = ctx.core.select(actor, Some(chat), id).await?;
    let owner = ctx.core.task(id).map(|t| t.owner);
    match paused.choose().await {
        Ok(true) => {
            ctx.live.open(ctx, Key::Chat(chat.chat), chat, reply, *actor, Scope::All).await?;
            Ok(())
        }
        Ok(false) => Ok(()),
        Err(CoreError::Refused(refusal)) if refusal.key == "gate.size_limit" || refusal.key == "gate.storage_limit" => {
            let by = match owner {
                Some(owner) => ctx.core.telegram_id(owner).await?,
                None => None,
            };
            let arg = |name| refusal.args.iter().find(|(k, _)| *k == name).map_or("", |(_, v)| v.as_str());
            let over = if refusal.key == "gate.storage_limit" {
                tr.get(refusal.key, &[("limit", arg("limit"))])
            } else {
                limit_text(tr, arg("name"), arg("bytes").parse().unwrap_or_default())
            };
            let text = Rendered::title(tr.get("tg_status.stopped.title", &[]));
            let text = text.rows([(tr.get("tg_status.row.user", &[]), ctx.tag(tr, by))]).remark(over);
            ctx.transport.send(chat, reply, &text).await?;
            Ok(())
        }
        Err(error) => Err(error.into()),
    }
}

pub(super) async fn say(ctx: &Ctx, call: &Call, text: Rendered) -> Result<(), HandlerError> {
    ctx.reply(&call.message, &text).await?;
    Ok(())
}

pub(super) async fn not_found(ctx: &Ctx, call: &Call, gid: &str) -> Result<(), HandlerError> {
    say(ctx, call, no_task(ctx, &call.tr, gid)).await
}

pub fn sel_press(ctx: Arc<Ctx>, press: Press) -> Handled {
    Box::pin(async move {
        let at = press.callback.message;
        let Ok(id) = press.data.args().parse().map(TaskId) else { return Err(CallbackError::Malformed.into()) };
        match press.data.action() {
            "cancel" => ctx.core.cancel(&press.actor, Some(at.chat), id).await.map_err(select::not_yours)?,
            "done" => ctx.core.done_selecting(&press.actor, Some(at.chat), id).await.map_err(select::not_yours)?,
            "all" => select::all(&ctx, &press.actor, at.chat, PromptId(id.0)).await?,
            _ => return Err(CallbackError::Malformed.into()),
        }
        ctx.transport.answer(press.callback.id, &Rendered::new(), false).await?;
        Ok(())
    })
}

#[cfg(test)]
mod tests;
