//! `/lockmysession` and the Accounts page's session. `lock_session`: the command; `forget`: wipes the key and closes
//! the pooled client once unused; `lock_now`: the Lock session button; `set`: asks passphrase then session, private
//! chat only; `no`: says why it was not saved; `remove`: deletes the record and its key; `status`: whether it is open
//! and Lock session shows.

use std::sync::Arc;

use rmlx_types::{Actor, ChatRef, UserId};

use crate::client::transport::TransportError;
use crate::dispatch::handler::{Call, Ctx, Handled, HandlerError, Press};
use crate::ui::format::time;
use crate::ui::passphrase::{Reply, ask_in_pm};
use crate::ui::render::{Rendered, Tr};

const MIN_PASSPHRASE: usize = 8;
const MIN_SESSION: usize = 300;

pub fn lock_session(ctx: Arc<Ctx>, call: Call) -> Handled {
    Box::pin(async move {
        forget(&ctx, &call.actor);
        let locked = Rendered::title(call.tr.get("tg_session.purged", &[]));
        ctx.reply(&call.message, &locked.note(call.tr.get("tg_session.purged_about", &[]))).await?;
        Ok(())
    })
}

pub fn forget(ctx: &Ctx, actor: &Actor) -> bool {
    ctx.sessions.forget(actor.user);
    ctx.core.lock_session(actor)
}

pub async fn lock_now(ctx: &Ctx, press: &Press) -> Result<(), HandlerError> {
    forget(ctx, &press.actor);
    let purged = Rendered::from(press.tr.get("tg_session.purged_alert", &[]));
    Ok(ctx.transport.answer(press.callback.id, &purged, true).await?)
}

pub async fn set(ctx: &Ctx, press: &Press, chat: ChatRef) -> Result<bool, HandlerError> {
    let (telegram, pm, tr) = (press.callback.from.id, press.callback.message.chat, &press.tr);
    if pm.chat != telegram {
        let private = Rendered::from(tr.get("tg_session.private_only", &[]));
        ctx.transport.answer(press.callback.id, &private, true).await?;
        return Ok(false);
    }
    ctx.transport.answer(press.callback.id, &Rendered::new(), false).await?;
    let user = press.actor.user;
    let Reply::Text(passphrase) =
        ask_in_pm(ctx, telegram, user, &tr.get("tg_session.step_passphrase", &[]), false).await?
    else {
        return Ok(true);
    };
    if passphrase.expose().chars().count() < MIN_PASSPHRASE {
        no(ctx, pm, tr, "tg_session.short_passphrase").await?;
        return Ok(true);
    }
    let Reply::Text(session) = ask_in_pm(ctx, telegram, user, &tr.get("tg_session.step_session", &[]), false).await?
    else {
        return Ok(true);
    };
    let session = session.expose().trim();
    if session.chars().count() < MIN_SESSION {
        no(ctx, pm, tr, "tg_session.not_session").await?;
        return Ok(true);
    }
    ctx.core.seal_session(&press.actor, Some(chat), passphrase.expose(), session).await?;
    let sealed = Rendered::title(tr.get("tg_session.sealed", &[])).note(tr.get("tg_session.sealed_about", &[]));
    ctx.transport.send(pm, None, &sealed).await?;
    Ok(true)
}

async fn no(ctx: &Ctx, pm: ChatRef, tr: &Tr, why: &str) -> Result<(), TransportError> {
    let failed = Rendered::title(tr.get("tg_session.failed", &[])).note(tr.get(why, &[]));
    ctx.transport.send(pm, None, &failed).await.map(drop)
}

pub async fn remove(ctx: &Ctx, actor: &Actor, chat: ChatRef) -> Result<(), HandlerError> {
    ctx.core.remove_session(actor, Some(chat)).await?;
    ctx.sessions.forget(actor.user);
    Ok(())
}

pub fn status(ctx: &Ctx, tr: &Tr, user: UserId, exists: bool) -> (String, bool) {
    match ctx.core.session_left(user).filter(|_| exists) {
        Some(left) => (tr.get("tg_session.unlocked", &[("left", &time(left.as_secs()))]), true),
        None => (tr.get("tg_session.locked", &[]), false),
    }
}

#[cfg(test)]
mod tests;
