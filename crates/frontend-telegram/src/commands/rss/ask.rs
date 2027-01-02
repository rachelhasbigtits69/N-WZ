//! The `/rss` wait: `ask` returns the presser's next text message in the menu's chat, or `None` on timeout or when a
//! menu press or newer wait ends it.

use std::time::Duration;

use tokio::time::{Instant, sleep_until};

use crate::client::transport::Message;
use crate::dispatch::handler::{Ctx, HandlerError, Press};

use super::menu;

const WAIT: Duration = Duration::from_secs(60);

pub(crate) async fn ask(ctx: &Ctx, press: &Press) -> Result<Option<Message>, HandlerError> {
    let (menu_at, user) = (press.callback.message, press.callback.from.id);
    let deadline = Instant::now() + WAIT;
    let mut next = ctx.waiters.watch(menu_at.chat.chat, user, Some(menu_at.id));
    loop {
        tokio::select! {
            got = &mut next => match got {
                Ok(message) if !message.text.is_empty() => return Ok(Some(message)),
                Ok(_) => next = ctx.waiters.watch(menu_at.chat.chat, user, Some(menu_at.id)),
                Err(_) => return Ok(None),
            },
            () = sleep_until(deadline) => {
                drop(next);
                ctx.waiters.forget_closed();
                menu::update(ctx, press).await?;
                return Ok(None);
            }
        }
    }
}
