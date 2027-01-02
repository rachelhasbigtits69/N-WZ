//! `/status` and its buttons. `status`: every task, or one user's with `me` or an id; `status_press`: page buttons for
//! anyone who may list tasks; `task_press`: one task's Cancel, which asks first, Select Files and Start Now, each
//! refused by the core to people without the right.

use std::sync::Arc;

use rmlx_engine::core::CoreError;
use rmlx_types::TaskId;
use tracing::warn;

use super::cancel::{force, may_stop};
use super::select;
use crate::dispatch::callback::{CallbackError, Menu};
use crate::dispatch::handler::{Call, Ctx, Handled, HandlerError, Press};
use crate::ui::live::{Key, Scope};
use crate::ui::menu::MENU_LIFE;
use crate::ui::render::Rendered;
use crate::ui::status::{idle, sure};
use crate::ui::unfinished::safe;

pub fn status(ctx: Arc<Ctx>, call: Call) -> Handled {
    Box::pin(async move {
        let (actor, at) = (call.actor, call.message.at);
        let user = match call.args.split_whitespace().next() {
            Some("me" | "-me") => Some(actor.user),
            Some(id) => match id.parse::<i64>() {
                Ok(id) => Some(ctx.core.identify(id).await?),
                Err(_) => None,
            },
            None => None,
        };
        let (key, scope) = match user {
            Some(user) => (Key::User(user), Scope::Of(user)),
            None => (Key::Chat(at.chat.chat), Scope::All),
        };
        if ctx.live.open(&ctx, key, at.chat, None, actor, scope).await? {
            if let Err(error) = ctx.transport.delete(at).await {
                warn!(%error, "the /status message wasn't deleted");
            }
            return Ok(());
        }
        let sent = ctx.reply(&call.message, &idle(&ctx, &call.tr)).await?;
        ctx.fade([at, sent], 90);
        Ok(())
    })
}

pub fn status_press(ctx: Arc<Ctx>, press: Press) -> Handled {
    Box::pin(async move {
        let at = press.callback.message;
        ctx.core.list(&press.actor, Some(at.chat), false).await?;
        if matches!(press.data.action(), "x" | "xy" | "xn" | "sel" | "fs") {
            return task_press(&ctx, &press).await;
        }
        let live = ctx.live.press(&ctx, at, press.data.action(), press.data.args()).await?;
        let answer = if live { Rendered::new() } else { Rendered::from(press.tr.get("tg.press.invalid", &[])) };
        ctx.transport.answer(press.callback.id, &answer, !live).await?;
        Ok(())
    })
}

async fn task_press(ctx: &Arc<Ctx>, press: &Press) -> Result<(), HandlerError> {
    let (at, tr, actor) = (press.callback.message, &press.tr, press.actor);
    let Ok(id) = press.data.args().parse().map(TaskId) else { return Err(CallbackError::Malformed.into()) };
    let answer = |text: Rendered| async move { ctx.transport.answer(press.callback.id, &text, false).await };
    let action = press.data.action();
    if matches!(action, "xy" | "xn") {
        ctx.menus.close(at.chat.chat, at.id);
        ctx.transport.delete(at).await?;
    }
    let gone = Rendered::from(tr.get("tg_status.forcestart.gone", &[]));
    match action {
        "xn" => answer(Rendered::new()).await?,
        "xy" => match ctx.core.cancel(&actor, Some(at.chat), id).await {
            Err(CoreError::NoTask) => answer(gone).await?,
            done => {
                done?;
                answer(Rendered::new()).await?;
            }
        },
        "fs" => match force(ctx, &actor, at.chat, id, None).await {
            Err(CoreError::NoTask) => answer(gone).await?,
            key => answer(tr.get(&format!("tg_status.forcestart.{}", key?), &[]).into()).await?,
        },
        "sel" => {
            answer(Rendered::new()).await?;
            select::choose(ctx, tr, &actor, (at.chat, None), id).await?;
        }
        _ => {
            let Some(task) = ctx.core.task(id) else { return Ok(answer(gone).await?) };
            if !may_stop(ctx, &actor, at.chat, &task).await {
                return Ok(answer(tr.get("tg.press.not_yours", &[]).into()).await?);
            }
            answer(Rendered::new()).await?;
            let by = ctx.tag(tr, ctx.core.telegram_id(task.owner).await?);
            let asked = ctx.transport.send(at.chat, None, &sure(tr, &task, by, safe(ctx, at.chat.chat))).await?;
            let expires = ctx.clock.now() + MENU_LIFE;
            ctx.menus.open(asked.chat.chat, asked.id, Menu { area: "status", owner: Some(actor.user), expires });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use rmlx_types::ChatRef;

    use super::{status, status_press};
    use crate::client::transport::{Callback, Message, MessageRef, Sent, Transport, User};
    use crate::dispatch::handler::{Call, HandlerError, Press};
    use crate::testing::{Harness, OWNER, harness, submit};
    use crate::ui::render::Rendered;

    const GROUP: ChatRef = ChatRef { chat: -1_001_000_000_001, thread: None };

    async fn call(h: &Harness, from: i64, args: &str) -> Result<(), HandlerError> {
        let actor = h.actor(from).await;
        let mut message = Message::new(MessageRef { chat: GROUP, id: 77 }, format!("/status {args}"));
        message.sender = Some(User { id: from, name: "u".into(), username: None, ..User::default() });
        h.fake.add_message(message.clone());
        let tr = h.ctx.tr(actor.user).await;
        status(Arc::clone(&h.ctx), Call { actor, role: None, message, name: "status", args: args.into(), tr }).await
    }

    async fn press(h: &Harness, from: i64, at: MessageRef, data: &str) -> Result<Rendered, HandlerError> {
        let actor = h.actor(from).await;
        let user = User { id: from, name: "u".into(), username: None, ..User::default() };
        let callback = Callback { id: 9, from: user, message: at, data: data.into() };
        let data = h.ctx.menus.press(at.chat.chat, at.id, actor.user, data, h.ctx.clock.now())?;
        let tr = h.ctx.tr(actor.user).await;
        status_press(Arc::clone(&h.ctx), Press { actor, role: None, callback, data, tr }).await?;
        let [Sent::Edit { rendered, .. }, Sent::Answer { alert: false, .. }] = &h.fake.take()[..] else { panic!() };
        Ok(rendered.clone())
    }

    #[tokio::test]
    async fn status_pages() {
        let h = harness("STATUS_LIMIT = 1").await;
        let owner = h.actor(OWNER).await;
        submit(&h, owner, GROUP, 1, "magnet:x").await;
        submit(&h, owner, GROUP, 2, "magnet:x").await;
        h.clock.advance(Duration::from_secs(90));
        call(&h, OWNER, "").await.unwrap();
        let [Sent::Send { at, reply_to: None, rendered }, Sent::Delete(_)] = &h.fake.take()[..] else { panic!() };
        insta::assert_snapshot!("status_pages_open", rendered);
        insta::assert_snapshot!("status_pages_next", press(&h, OWNER, *at, "status:nex").await.unwrap());
        insta::assert_snapshot!("status_pages_overview", press(&h, OWNER, *at, "status:ov").await.unwrap());
        assert!(press(&h, OWNER, *at, "status:ref").await.unwrap().to_string().contains("2/2"));

        let refused = press(&h, 555, *at, "status:ref").await;
        assert!(matches!(refused, Err(HandlerError::Core(_))), "no role in this chat");
    }

    #[tokio::test(start_paused = true)]
    async fn with_no_task_the_idle_page_goes_after_90_seconds() {
        let h = harness("").await;
        call(&h, OWNER, "").await.unwrap();
        let [Sent::Send { at, rendered, .. }] = &h.fake.take()[..] else { panic!() };
        insta::assert_snapshot!("status_idle", rendered);
        tokio::time::sleep(Duration::from_secs(91)).await;
        while h.fake.take().is_empty() {
            tokio::task::yield_now().await;
        }
        let at = *at;
        assert!(h.fake.messages(GROUP.chat, &[77, at.id]).await.unwrap().iter().all(Option::is_none));
    }
}
