//! Passphrase questions in the user's private chat, answered by their next text, which is deleted at once.
//! `ask_in_pm`: asks with Cancel; `ask`: the vault's unlock prompt, always in PM, returning at once; `Reply`: how a
//! wait ended. An unlock wait owns the PM: it ends other waits there and none ends it.

use std::sync::Arc;
use std::time::Duration;

use rmlx_engine::core::tasks::TaskInfo;
use rmlx_engine::vault::Ended;
use rmlx_types::{Actor, Answer, ChatRef, PromptId, Secret, Surface, UserId};
use tracing::warn;

use crate::client::transport::TransportError;
use crate::dispatch::callback::Menu;
use crate::dispatch::handler::{Ctx, HandlerError};
use crate::ui::menu::button;
use crate::ui::render::{ButtonStyle, Rendered};

const WAIT: Duration = Duration::from_secs(120);

#[derive(Debug)]
pub(crate) enum Reply {
    Text(Secret),
    Cancelled,
    TimedOut,
}

pub(crate) async fn ask_in_pm(
    ctx: &Ctx,
    telegram: i64,
    user: UserId,
    body: &str,
    unlock: bool,
) -> Result<Reply, TransportError> {
    let pm = ChatRef { chat: telegram, thread: None };
    let tr = ctx.tr(user).await;
    let cancel = button(tr.get("tg_session.cancel", &[]), "prompt", "px", "0:0").map(|b| b.styled(ButtonStyle::Danger));
    let at = ctx.transport.send(pm, None, &Rendered::read(body).row(cancel)).await?;
    ctx.menus.open(pm.chat, at.id, Menu { area: "prompt", owner: Some(user), expires: ctx.clock.now() + WAIT });
    let deadline = tokio::time::Instant::now() + WAIT;
    let reply = loop {
        let next = if unlock {
            ctx.waiters.own(pm.chat, telegram, Some(at.id))
        } else {
            ctx.waiters.watch(pm.chat, telegram, Some(at.id))
        };
        match tokio::time::timeout_at(deadline, next).await {
            Ok(Ok(message)) if !message.text.is_empty() => {
                if let Err(error) = ctx.transport.delete(message.at).await {
                    warn!(%error, "the PM reply wasn't deleted");
                }
                break Reply::Text(Secret::new(message.text));
            }
            Ok(Ok(_)) => {}
            Ok(Err(_)) => break Reply::Cancelled,
            Err(_) => {
                ctx.waiters.forget_closed();
                break Reply::TimedOut;
            }
        }
    };
    if !matches!(reply, Reply::Cancelled) {
        ctx.menus.close(pm.chat, at.id);
    }
    Ok(reply)
}

pub async fn ask(ctx: &Arc<Ctx>, task: &TaskInfo, id: PromptId, key: &str) -> Result<(), HandlerError> {
    let actor = Actor { user: task.owner, surface: Surface::Telegram };
    let Some(telegram) = ctx.core.telegram_id(task.owner).await? else {
        ctx.core.end_unlock(&actor, Ended::Unreachable);
        return Ok(());
    };
    let chat = task.origin.telegram().map(|(chat, _)| chat);
    let body = ctx.tr(task.owner).await.get(key, &[]);
    let ctx = Arc::clone(ctx);
    tokio::spawn(async move {
        match ask_in_pm(&ctx, telegram, actor.user, &body, true).await {
            Ok(Reply::Text(passphrase)) => {
                if let Err(error) = ctx.core.answer(&actor, chat, id, Answer::Text(passphrase)).await {
                    warn!(%error, "the passphrase wasn't handed to the vault");
                }
            }
            Ok(Reply::Cancelled) => {
                ctx.core.answer(&actor, chat, id, Answer::Text(Secret::new(""))).await.ok();
            }
            Ok(Reply::TimedOut) => {}
            Err(error) => {
                warn!(%error, "the passphrase prompt couldn't reach the user's PM");
                ctx.core.end_unlock(&actor, Ended::Unreachable);
            }
        }
    });
    Ok(())
}

#[cfg(test)]
mod tests;
