//! Waits for the presser's next message on a settings menu, with a countdown. `wait`: returns the input, already
//! deleted unless a file, which the caller deletes after download; `refused`: blocks a wait while the vault unlock
//! waits; `Wanted`, `Input`: kinds.

use std::time::Duration;

use tokio::time::{Instant, interval_at, sleep_until};
use tracing::warn;

use crate::client::transport::{Message, TransportError};
use crate::dispatch::handler::{Ctx, Press};
use crate::ui::render::Rendered;

const WAIT: Duration = Duration::from_secs(60);
const TICK: Duration = Duration::from_secs(8);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wanted {
    Text,
    Photo,
    Document,
    TextOrDocument,
}

impl Wanted {
    fn takes(self, message: &Message) -> bool {
        let (text, document) = (!message.text.is_empty(), message.document.is_some());
        match self {
            Self::Text => text,
            Self::Photo => message.photo.is_some() || document,
            Self::Document => document,
            Self::TextOrDocument => text || document,
        }
    }
}

#[derive(Debug)]
pub enum Input {
    Got(Box<Message>),
    TimedOut,
    Ended,
}

pub async fn wait(ctx: &Ctx, press: &Press, wanted: Wanted, page: &Rendered) -> Input {
    let (menu, user) = (press.callback.message, press.callback.from.id);
    let deadline = Instant::now() + WAIT;
    let mut ticks = interval_at(Instant::now() + TICK, TICK);
    let mut next = ctx.waiters.watch(menu.chat.chat, user, Some(menu.id));
    loop {
        tokio::select! {
            got = &mut next => match got {
                Ok(message) if wanted.takes(&message) => {
                    let file = message.document.is_some() || message.photo.is_some();
                    if !file && let Err(error) = ctx.transport.delete(message.at).await {
                        warn!(%error, "the user's input wasn't deleted");
                    }
                    return Input::Got(Box::new(message));
                }
                Ok(_) => next = ctx.waiters.watch(menu.chat.chat, user, Some(menu.id)),
                Err(_) if ctx.waiters.unlocking(menu.chat.chat, user) => return Input::TimedOut,
                Err(_) => {
                    if ctx.waiters.replaced(menu.chat.chat, user, menu.id)
                        && let Err(error) = ctx.transport.edit(menu, page).await
                    {
                        warn!(%error, "the page wasn't redrawn");
                    }
                    return Input::Ended;
                }
            },
            _ = ticks.tick() => {
                let left = deadline.saturating_duration_since(Instant::now()).as_secs().to_string();
                let shown = page.clone().rows([(
                    press.tr.get("tg.input.time_left", &[]),
                    press.tr.get("tg.input.seconds", &[("seconds", &left)]),
                )]);
                if let Err(error) = ctx.transport.edit(menu, &shown).await {
                    warn!(%error, "the time left wasn't shown");
                }
            }
            () = sleep_until(deadline) => {
                drop(next);
                ctx.waiters.forget_closed();
                return Input::TimedOut;
            }
        }
    }
}

pub async fn refused(ctx: &Ctx, press: &Press) -> Result<bool, TransportError> {
    if !ctx.waiters.unlocking(press.callback.message.chat.chat, press.callback.from.id) {
        return Ok(false);
    }
    let first = Rendered::from(press.tr.get("tg.input.unlock_first", &[]));
    ctx.transport.answer(press.callback.id, &first, true).await?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use rmlx_types::ChatRef;
    use tokio::sync::Notify;

    use super::{Input, Wanted, wait};
    use crate::client::transport::{Callback, Incoming, Message, MessageRef, Sent, User};
    use crate::dispatch::callback::Menu;
    use crate::dispatch::handler::{Area, Ctx, Handled, Op, Press};
    use crate::dispatch::router::Router;
    use crate::testing::{Harness, OWNER};
    use crate::ui::render::Rendered;

    const MENU: MessageRef = MessageRef { chat: ChatRef { chat: -100, thread: None }, id: 50 };
    static WAITING: Notify = Notify::const_new();

    fn edit(ctx: Arc<Ctx>, press: Press) -> Handled {
        Box::pin(async move {
            WAITING.notify_one();
            let said = match wait(&ctx, &press, Wanted::Text, &Rendered::from("page")).await {
                Input::Got(message) => message.text,
                Input::TimedOut => "timed out".into(),
                Input::Ended => "ended".into(),
            };
            ctx.transport.send(MENU.chat, None, &Rendered::from(said)).await?;
            Ok(())
        })
    }

    const AREAS: &[Area] = &[Area { name: "userset", op: Op::Open, run: edit }];

    fn from(id: i64) -> User {
        User { id, name: "u".into(), username: None, ..User::default() }
    }

    fn said(sent: &[Sent]) -> Vec<String> {
        sent.iter()
            .filter_map(|s| if let Sent::Send { rendered, .. } = s { Some(rendered.text()) } else { None })
            .collect()
    }

    #[tokio::test]
    async fn another_users_reply_is_ignored_and_a_press_on_the_menu_ends_the_wait() {
        let (h, r) = (Harness::new("").await, Router::with_tables(&[], AREAS));
        let expires = h.ctx.clock.now() + Duration::from_secs(60);
        h.ctx.menus.open(MENU.chat.chat, MENU.id, Menu { area: "userset", owner: None, expires });
        let press =
            |id| Incoming::Callback(Callback { id, from: from(OWNER), message: MENU, data: "userset:edit".into() });
        let text = |user, id, text| {
            let at = MessageRef { chat: MENU.chat, id };
            Incoming::Message(Message { sender: Some(from(user)), ..Message::new(at, text) })
        };
        let first = r.handle(&h.ctx, press(1)).await.unwrap();
        WAITING.notified().await;
        assert!(r.handle(&h.ctx, text(7, 60, "not yours")).await.is_none());
        let second = r.handle(&h.ctx, press(2)).await.unwrap();
        first.await.unwrap();
        WAITING.notified().await;
        assert!(r.handle(&h.ctx, text(OWNER, 61, "mine")).await.is_none());
        second.await.unwrap();
        let sent = h.fake.take();
        assert_eq!(said(&sent), ["ended", "mine"]);
        let deleted: Vec<_> =
            sent.iter().filter_map(|s| if let Sent::Delete(at) = s { Some(at.id) } else { None }).collect();
        assert_eq!(deleted, [61], "only the presser's input is taken and deleted");
    }
}
