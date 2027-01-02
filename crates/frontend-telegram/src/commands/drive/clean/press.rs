//! `/gdclean`'s button presses, rechecking the user and ignoring presses while one is handled. `press`: routes a
//! button press; `picking`, `browsing`: picker and browser presses; `Outcome`, `act`, `go`: what a press does;
//! `finish`: ends the session; `item`: the entry by index into the server-side listing, never an id or name from the
//! callback.

use std::sync::Arc;

use rmlx_types::{Entry, RemoteRef};

use super::super::browser::{Browser, PICK_STEPS};
use super::view::{confirm, page, picker_page};
use super::{End, Key, Pick, key, list, pickers, sessions};
use crate::dispatch::callback::CallbackError;
use crate::dispatch::handler::{Ctx, Handled, HandlerError, Press};
use crate::ui::format::size;
use crate::ui::render::{self, Rendered};

pub(super) fn press(ctx: Arc<Ctx>, press: Press) -> Handled {
    Box::pin(async move {
        match press.data.action() {
            "cat" | "cstart" | "ccancel" => {
                ctx.transport.answer(press.callback.id, &Rendered::new(), false).await?;
                picking(&ctx, press).await
            }
            "open" | "info" | "del" | "confirm" | "cancel_del" | "pre" | "nex" | "ps" | "back" | "root" | "cancel" => {
                browsing(&ctx, press).await
            }
            _ => Err(CallbackError::Malformed.into()),
        }
    })
}

async fn picking(ctx: &Ctx, press: Press) -> Result<(), HandlerError> {
    let at = press.callback.message;
    let edit = {
        let mut all = pickers();
        let Some(picking) = all.get_mut(&key(ctx, at)) else { return Err(CallbackError::Unknown.into()) };
        if picking.user != press.actor.user {
            return Err(CallbackError::NotYours.into());
        }
        match press.data.action() {
            "ccancel" => {
                if let Some(end) = picking.end.take() {
                    let _ = end.send(Pick::Cancelled);
                }
                None
            }
            "cstart" => {
                if picking.ready
                    && let Some(end) = picking.end.take()
                {
                    let _ = end.send(Pick::Started);
                }
                None
            }
            "cat" => {
                let Ok(picked) = press.data.args().parse::<usize>() else {
                    return Err(CallbackError::Malformed.into());
                };
                let Some((_, id)) = picking.cats.get(picked) else { return Err(CallbackError::Malformed.into()) };
                let start = !id.is_empty();
                picking.picked = picked;
                picking.ready = start;
                Some(picker_page(&press.tr, &picking.cats, picked, start))
            }
            _ => return Err(CallbackError::Malformed.into()),
        }
    };
    if let Some(rendered) = edit {
        ctx.transport.edit(at, &rendered).await?;
    }
    Ok(())
}

async fn browsing(ctx: &Ctx, press: Press) -> Result<(), HandlerError> {
    let at = press.callback.message;
    let key = key(ctx, at);
    let taken = {
        let mut all = sessions();
        let Some(session) = all.get_mut(&key) else { return Err(CallbackError::Unknown.into()) };
        if session.user != press.actor.user {
            return Err(CallbackError::NotYours.into());
        }
        if session.busy || session.end.is_none() {
            None
        } else {
            session.busy = true;
            Some((session.browser.clone(), session.pending.take()))
        }
    };
    let Some((mut browsing, mut pending)) = taken else {
        ctx.transport.answer(press.callback.id, &Rendered::new(), false).await?;
        return Ok(());
    };
    if press.data.action() == "cancel" {
        let answered = ctx.transport.answer(press.callback.id, &Rendered::new(), false).await;
        finish(&key, End::Cancelled);
        return answered.map_err(Into::into);
    }
    let done = act(ctx, &press, &mut browsing, &mut pending).await;
    if let Some(session) = sessions().get_mut(&key) {
        session.browser = browsing;
        session.pending = pending;
        session.busy = false;
    }
    let Outcome { edit, alert, failed } = done?;
    if let Some(error) = failed {
        finish(&key, End::Failed(error));
    }
    let answered = match &alert {
        Some(said) => ctx.transport.answer(press.callback.id, said, true).await,
        None => ctx.transport.answer(press.callback.id, &Rendered::new(), false).await,
    };
    if let Some(rendered) = edit {
        ctx.transport.edit(at, &rendered).await?;
    }
    answered.map_err(Into::into)
}

#[derive(Default)]
struct Outcome {
    edit: Option<Rendered>,
    alert: Option<Rendered>,
    failed: Option<String>,
}

impl Outcome {
    fn shown(ctx: &Ctx, press: &Press, browsing: &Browser) -> Self {
        let page = page(&press.tr, browsing, &*ctx.config, ctx.clock.now());
        Self { edit: Some(page), ..Self::default() }
    }
}

async fn act(
    ctx: &Ctx,
    press: &Press,
    browsing: &mut Browser,
    pending: &mut Option<Entry>,
) -> Result<Outcome, CallbackError> {
    let tr = &press.tr;
    let args = press.data.args();
    let mut done = Outcome::default();
    match press.data.action() {
        "pre" => {
            browsing.page_left();
            done = Outcome::shown(ctx, press, browsing);
        }
        "nex" => {
            browsing.page_right();
            done = Outcome::shown(ctx, press, browsing);
        }
        "ps" => {
            let step = args.parse().ok().filter(|step| PICK_STEPS.contains(step)).ok_or(CallbackError::Malformed)?;
            if step != browsing.page_step {
                browsing.page_step = step;
                done = Outcome::shown(ctx, press, browsing);
            }
        }
        "cancel_del" => {
            *pending = None;
            done = Outcome::shown(ctx, press, browsing);
        }
        "del" => {
            let entry = item(browsing, args)?;
            done.edit = Some(confirm(tr, &entry));
            *pending = Some(entry);
        }
        "info" => {
            let entry = item(browsing, args)?;
            let args = [
                ("name", entry.name.as_str()),
                ("size", &entry.size.map(size).unwrap_or_default()),
                ("mime", entry.mime.as_deref().unwrap_or("Unknown")),
            ];
            let key = if entry.size.is_some() { "tg_drive.clean.info" } else { "tg_drive.clean.info_no_size" };
            done.alert = Some(Rendered::from(tr.get(key, &args)));
        }
        "open" => {
            let entry = item(browsing, args)?;
            browsing.open(&entry);
            done = go(ctx, press, browsing, &entry.id).await;
        }
        "back" => {
            let id = browsing.back();
            done = go(ctx, press, browsing, &id).await;
        }
        "root" => {
            let id = browsing.root();
            done = go(ctx, press, browsing, &id).await;
        }
        "confirm" => {
            if let Some(entry) = pending.take() {
                let chat = Some(press.callback.message.chat);
                let said = match ctx.core.remote_clean(&press.actor, chat, RemoteRef::Drive(entry.id)).await {
                    Ok(()) => Rendered::from(tr.get("tg_drive.del.deleted", &[])),
                    Err(error) => render::error(tr, &error),
                };
                let id = browsing.id.clone();
                done = go(ctx, press, browsing, &id).await;
                done.alert = Some(said);
            }
        }
        _ => return Err(CallbackError::Malformed),
    }
    Ok(done)
}

async fn go(ctx: &Ctx, press: &Press, browsing: &mut Browser, id: &str) -> Outcome {
    match list(ctx, &press.tr, &press.actor, Some(press.callback.message.chat), id).await {
        Ok(entries) => {
            browsing.listed(id, entries);
            Outcome::shown(ctx, press, browsing)
        }
        Err(error) => Outcome { failed: Some(error), ..Outcome::default() },
    }
}

fn finish(key: &Key, how: End) {
    if let Some(sender) = sessions().get_mut(key).and_then(|session| session.end.take()) {
        let _ = sender.send(how);
    }
}

fn item(browsing: &Browser, args: &str) -> Result<Entry, CallbackError> {
    args.parse::<usize>().ok().and_then(|at| browsing.items.get(at)).cloned().ok_or(CallbackError::Malformed)
}
