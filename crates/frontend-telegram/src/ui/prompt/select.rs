//! The chat side of the file selector. `ask`: shows Open the List, Done and Cancel, or takes every file and says so
//! when no base URL is set; `card`: the title and the name; `open_button`: WebApp or link to the selector; `all`: first
//! Done answers with every file; `start`: `/start sel<id>` sends the private-chat button; `not_yours`: the core's
//! refusal as an alert.

use std::collections::HashMap;
use std::sync::Arc;

use rmlx_engine::access::gates::Refusal;
use rmlx_engine::core::CoreError;
use rmlx_engine::core::tasks::TaskInfo;
use rmlx_engine::runtime::prompts::AnswerError;
use rmlx_types::{Actor, Answer, ChatRef, Prompt, PromptFile, PromptId, Surface};
use tracing::warn;

use crate::client::transport::MessageRef;
use crate::dispatch::callback::{Data, Menu};
use crate::dispatch::handler::{Call, Ctx, HandlerError};
use crate::ui::format::size;
use crate::ui::render::{Button, ButtonStyle, Rendered, Tr};

pub(super) async fn ask(
    ctx: &Arc<Ctx>,
    task: &TaskInfo,
    id: PromptId,
    files: &[PromptFile],
    again: bool,
    shown: &mut HashMap<PromptId, MessageRef>,
) -> Result<(), HandlerError> {
    let Some((chat, message)) = task.origin.telegram() else { return Ok(()) };
    let tr = ctx.tr(task.owner).await;
    let actor = Actor { user: task.owner, surface: Surface::Telegram };
    let base = ctx.core.base_url();
    if base.is_none() && !again {
        let notice = Rendered::from(tr.get("tg_select.not_available", &[]));
        if let Err(error) = ctx.transport.send(chat, Some(message), &notice).await {
            warn!(%error, "the notice about the base URL wasn't sent");
        }
        let all = Answer::Selected((0..files.len()).collect());
        if let Err(error) = ctx.core.answer(&actor, Some(chat), id, all).await {
            warn!(%error, "the selection without a base URL wasn't answered");
        }
        return Ok(());
    }
    let open = match base.as_deref() {
        Some(base) => open_button(ctx, base, &actor, chat, id, &tr).await,
        None => None,
    };
    let done = if again {
        Data::new("sel", "done", &task.id.0.to_string())
    } else {
        Data::new("sel", "all", &id.0.to_string())
    }
    .map(|data| Button::callback(tr.get("tg_select.done", &[]), data).styled(ButtonStyle::Success));
    let cancel = Data::new("sel", "cancel", &task.id.0.to_string())
        .map(|data| Button::callback(tr.get("tg_select.cancel", &[]), data).styled(ButtonStyle::Danger));
    let total = files.iter().map(|file| file.size).sum();
    let more = [("tg_done.count", files.len().to_string()), ("tg_status.row.size", size(total))];
    let rendered = card(&tr, &task.name, more)
        .row(open.into_iter().map(|b| b.styled(ButtonStyle::Primary)).chain(done))
        .row(cancel);
    let at = ctx.transport.send(chat, Some(message), &rendered).await?;
    ctx.menus.open(at.chat.chat, at.id, Menu { area: "sel", owner: None, expires: ctx.clock.now() + super::MENU_LIFE });
    shown.insert(id, at);
    Ok(())
}

fn card<const N: usize>(tr: &Tr, name: &str, more: [(&str, String); N]) -> Rendered {
    let rows = [("tg_status.row.name", name.to_owned())].into_iter().chain(more);
    let rows = rows.map(|(key, value)| (tr.get(key, &[]), Rendered::new().bold(value)));
    Rendered::title(tr.get("tg_status.title", &[])).about(tr.get("tg_done.count", &[])).rows(rows)
}

async fn open_button(ctx: &Ctx, base: &str, actor: &Actor, chat: ChatRef, id: PromptId, tr: &Tr) -> Option<Button> {
    let label = tr.get("tg_select.open", &[]);
    if chat.chat > 0 && base.starts_with("https://") {
        return Some(Button::web_app(label, format!("{base}/app/files?prompt={}", id.0)));
    }
    if chat.chat > 0 {
        let secret = match ctx.core.prompt_link(actor, Some(chat), id).await {
            Ok(secret) => secret,
            Err(error) => {
                warn!(%error, "the selector's link secret wasn't made");
                return None;
            }
        };
        return Some(Button::url(label, format!("{base}/app/files?prompt={}&key={secret}", id.0)));
    }
    let bot = ctx.transport.me().await.ok().and_then(|me| me.username)?;
    Some(Button::url(label, format!("https://t.me/{bot}?start=sel{}", id.0)))
}

pub async fn all(ctx: &Ctx, actor: &Actor, chat: ChatRef, id: PromptId) -> Result<(), HandlerError> {
    let pending = ctx.core.prompt(actor, Some(chat), id).await.map_err(not_yours)?;
    let Prompt::SelectFiles(files) = pending.prompt else { return Err(CoreError::Answer(AnswerError::Ended).into()) };
    let all = Answer::Selected((0..files.len()).collect());
    ctx.core.answer(actor, Some(chat), id, all).await.map_err(not_yours)?;
    Ok(())
}

pub(crate) fn not_yours(error: CoreError) -> CoreError {
    match error {
        CoreError::Auth(_) => {
            CoreError::Refused(Refusal { key: "tg_select.not_yours", args: Vec::new(), links: Vec::new() })
        }
        error => error,
    }
}

pub async fn start(ctx: &Ctx, call: &Call, prompt: PromptId) -> Result<(), HandlerError> {
    let pending = match ctx.core.prompt(&call.actor, None, prompt).await {
        Ok(pending) => pending,
        Err(error) => {
            ctx.reply(&call.message, &Rendered::from(call.tr.get(error.key(), &[]))).await?;
            return Ok(());
        }
    };
    let button = match ctx.core.base_url() {
        Some(base) => open_button(ctx, &base, &call.actor, call.message.at.chat, prompt, &call.tr).await,
        None => None,
    };
    let rendered = match button {
        Some(button) => card(&call.tr, &pending.name, []).row([button.styled(ButtonStyle::Primary)]),
        None => Rendered::from(call.tr.get("tg_select.not_available", &[])),
    };
    ctx.reply(&call.message, &rendered).await?;
    Ok(())
}

#[cfg(test)]
mod tests;
