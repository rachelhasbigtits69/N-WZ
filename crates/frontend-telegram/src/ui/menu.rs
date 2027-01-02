//! Menus and their buttons. `send_menu`: sends and records one; `close`, `take_menu`: delete it; `close_button`,
//! `grid`, `button`: builders; `keyed`: two a row; `footer`: Back and Close; `run_button`: opens a command.

use std::time::Duration;

use rmlx_types::UserId;

use crate::client::transport::MessageRef;
use crate::dispatch::callback::{Data, Menu};
use crate::dispatch::handler::{Call, Ctx, HandlerError, Press};
use crate::ui::render::{Button, Rendered, Tr};

pub(crate) const MENU_LIFE: Duration = Duration::from_secs(3600);

pub(crate) async fn send_menu(
    ctx: &Ctx,
    call: &Call,
    area: &'static str,
    owner: Option<UserId>,
    rendered: &Rendered,
) -> Result<MessageRef, HandlerError> {
    let at = ctx.reply(&call.message, rendered).await?;
    ctx.menus.open(at.chat.chat, at.id, Menu { area, owner, expires: ctx.clock.now() + MENU_LIFE });
    Ok(at)
}

pub(crate) async fn close(ctx: &Ctx, press: &Press) -> Result<(), HandlerError> {
    if let Some(command) = take_menu(ctx, press.callback.message).await? {
        ctx.transport.delete(command).await?;
    }
    Ok(())
}

pub(crate) async fn take_menu(ctx: &Ctx, at: MessageRef) -> Result<Option<MessageRef>, HandlerError> {
    ctx.menus.close(at.chat.chat, at.id);
    let reply = ctx.transport.messages(at.chat.chat, &[at.id]).await?.pop().flatten().and_then(|m| m.reply);
    ctx.transport.delete(at).await?;
    Ok(reply.map(|m| m.at))
}

pub(crate) fn close_button(tr: &Tr, area: &str) -> Option<Button> {
    button(tr.get("menu.close", &[]), area, "close", "")
}

pub(crate) fn grid(rendered: Rendered, buttons: Vec<Button>, cols: usize) -> Rendered {
    let mut rows = buttons.into_iter().peekable();
    let mut rendered = rendered;
    while rows.peek().is_some() {
        rendered = rendered.row(rows.by_ref().take(cols));
    }
    rendered
}

pub(crate) fn keyed(rendered: Rendered, buttons: impl IntoIterator<Item = Option<Button>>) -> Rendered {
    grid(rendered, buttons.into_iter().flatten().collect(), 2)
}

pub(crate) fn footer(tr: &Tr, rendered: Rendered, area: &str, back: &str, args: &str) -> Rendered {
    keyed(rendered, [button(tr.get("menu.back", &[]), area, back, args), close_button(tr, area)])
}

pub(crate) fn button(text: String, area: &str, action: &str, args: &str) -> Option<Button> {
    Some(Button::callback(text, Data::new(area, action, args).ok()?))
}

pub(crate) fn run_button(text: String, command: &str) -> Option<Button> {
    button(text, "run", "cmd", command)
}
