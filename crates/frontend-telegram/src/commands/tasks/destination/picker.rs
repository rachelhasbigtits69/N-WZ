//! Dump-chat and category pickers. `ask`: shows names to the sender and returns the ticked one, also on timeout, which
//! it tells, or none on cancel, told with the text of the key `cancelled`; `dest_press`: handles ticks, Done and
//! Cancel; `render`: button layout.

pub(crate) mod remote;

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio::sync::oneshot;
use tokio::time::Instant;
use tracing::warn;

use crate::client::transport::MessageRef;
use crate::dispatch::callback::{CallbackError, Menu};
use crate::dispatch::handler::{Call, Ctx, Handled, HandlerError, Press};
use crate::ui::menu::{button, grid};
use crate::ui::render::{ButtonStyle, Rendered, Tr};

const LIFE: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Dump,
    Category,
}

#[derive(Debug)]
struct Open {
    kind: Kind,
    names: Vec<String>,
    picked: usize,
    opened: Instant,
    end: Option<oneshot::Sender<bool>>,
}

type Key = (usize, i64, i64);

static OPEN: LazyLock<Mutex<HashMap<Key, Open>>> = LazyLock::new(Mutex::default);

fn open() -> MutexGuard<'static, HashMap<Key, Open>> {
    OPEN.lock().unwrap_or_else(PoisonError::into_inner)
}

fn key(ctx: &Ctx, at: MessageRef) -> Key {
    (std::ptr::from_ref(ctx).addr(), at.chat.chat, at.id)
}

pub(in crate::commands::tasks) async fn ask(
    ctx: &Ctx,
    call: &Call,
    kind: Kind,
    names: Vec<String>,
    unknown: Option<&str>,
    cancelled: &str,
) -> Result<Option<usize>, HandlerError> {
    let rendered = render(&call.tr, kind, &names, 0, unknown, LIFE);
    let at = ctx.reply(&call.message, &rendered).await?;
    let menu = Menu { area: "dest", owner: Some(call.actor.user), expires: ctx.clock.now() + LIFE };
    ctx.menus.open(at.chat.chat, at.id, menu);
    let (end, ended) = oneshot::channel();
    open().insert(key(ctx, at), Open { kind, names, picked: 0, opened: Instant::now(), end: Some(end) });
    let ended = tokio::time::timeout(LIFE, ended).await;
    ctx.menus.close(at.chat.chat, at.id);
    let kept = open().remove(&key(ctx, at));
    let picked = kept.as_ref().map_or(0, |o| o.picked);
    if matches!(ended, Ok(Ok(true))) {
        ctx.transport.edit(at, &Rendered::from(call.tr.get(cancelled, &[]))).await?;
        return Ok(None);
    }
    let late = kept.filter(|_| ended.is_err()).and_then(|o| o.names.into_iter().nth(picked));
    let gone = match late {
        Some(name) => {
            let used = call.tr.get("ul_dump.timed_out", &[("name", &name)]);
            ctx.transport.edit(at, &Rendered::from(used)).await
        }
        None => ctx.transport.delete(at).await,
    };
    if let Err(error) = gone {
        warn!(%error, "the picker wasn't closed");
    }
    Ok(Some(picked))
}

pub fn dest_press(ctx: Arc<Ctx>, press: Press) -> Handled {
    Box::pin(async move {
        let at = press.callback.message;
        let edit = {
            let mut all = open();
            let Some(open) = all.get_mut(&key(&ctx, at)) else { return Err(CallbackError::Unknown.into()) };
            match (press.data.action(), press.data.args().parse::<usize>()) {
                (action @ ("done" | "cancel"), _) => {
                    if let Some(end) = open.end.take() {
                        let _ = end.send(action == "cancel");
                    }
                    None
                }
                ("pick", Ok(at)) if at < open.names.len() => {
                    open.picked = at;
                    let left = LIFE.saturating_sub(open.opened.elapsed());
                    Some(render(&press.tr, open.kind, &open.names, at, None, left))
                }
                _ => return Err(CallbackError::Malformed.into()),
            }
        };
        ctx.transport.answer(press.callback.id, &Rendered::new(), false).await?;
        if let Some(rendered) = edit {
            ctx.transport.edit(at, &rendered).await?;
        }
        Ok(())
    })
}

fn render(tr: &Tr, kind: Kind, names: &[String], picked: usize, unknown: Option<&str>, left: Duration) -> Rendered {
    let t = |key: &str, args: &[(&str, &str)]| tr.get(&format!("ul_dump.picker.{key}"), args);
    let (title, label) = match kind {
        Kind::Dump => ("dump", "dump_chat"),
        Kind::Category => ("category", "upload_category"),
    };
    let mut rendered = Rendered::title(t(title, &[]));
    if let Some(name) = unknown {
        rendered = rendered.note(t("unknown", &[])).plain(" ").code(name);
    }
    let left = left.as_secs().to_string();
    let chosen = names.get(picked).map(|name| (t(label, &[]), Rendered::new().code(name.as_str())));
    let closes = (t("timeout", &[]), t("seconds", &[("seconds", &left)]).into());
    rendered = rendered.fields(chosen.into_iter().chain([closes]));
    let named = names.iter().enumerate();
    let names = named
        .filter_map(|(at, name)| Some(button(name.clone(), "dest", "pick", &at.to_string())?.toggle(at == picked)));
    let cancel = button(t("cancel", &[]), "dest", "cancel", "").map(|b| b.styled(ButtonStyle::Danger));
    let done = button(t("done", &[("left", &left)]), "dest", "done", "").map(|b| b.styled(ButtonStyle::Primary));
    grid(rendered, names.collect(), 2).row(done.into_iter().chain(cancel))
}

#[cfg(test)]
mod tests;
