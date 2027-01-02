//! The Save Message button under leeched files. `save_press`: copies the button's own message to whoever pressed, in
//! their PM, or with `SAVE_MODE` in their first dump chat; `dump`: that chat, only one they set themselves and may post
//! in, checked at each press.

use std::sync::Arc;

use rmlx_types::py_literal::{self, PyValue};
use rmlx_types::{ChatRef, OptionValue, Settings, TgTarget};
use tracing::warn;

use crate::dispatch::callback::CallbackError;
use crate::dispatch::handler::{Ctx, Handled, HandlerError, Press};
use crate::ui::render::Rendered;
use crate::ui::unfinished::on;

pub fn save_press(ctx: Arc<Ctx>, press: Press) -> Handled {
    Box::pin(async move {
        if press.data.action() != "copy" {
            return Err(CallbackError::Forged.into());
        }
        let said = save(&ctx, &press).await?;
        let text = Rendered::from(press.tr.get(&format!("tg_done.extra.{said}"), &[]));
        ctx.transport.answer(press.callback.id, &text, true).await?;
        Ok(())
    })
}

async fn save(ctx: &Ctx, press: &Press) -> Result<&'static str, HandlerError> {
    if !on(ctx, "SAVE_MSG") {
        return Ok("save_off");
    }
    let user = press.callback.from.id;
    let own = ctx.config.user(press.actor.user).await.map_err(rmlx_engine::core::CoreError::from)?;
    let (to, failed) = if own.get("SAVE_MODE") == Some(OptionValue::Bool(true)) {
        let Some(chat) = dump(ctx, &own).await else { return Ok("no_dump") };
        if !ctx.transport.may_post(chat.chat, user).await.unwrap_or(false) {
            return Ok("no_rights");
        }
        (chat, "no_rights")
    } else {
        (ChatRef { chat: user, thread: None }, "start_first")
    };
    Ok(match ctx.transport.copy(press.callback.message, to, false, true).await {
        Ok(_) => "saved",
        Err(error) => {
            warn!(%error, "a message wasn't saved");
            failed
        }
    })
}

async fn dump(ctx: &Ctx, own: &dyn Settings) -> Option<ChatRef> {
    let value = own.get("LEECH_DUMP_CHATS").filter(|v| Some(v) != ctx.config.get("LEECH_DUMP_CHATS").as_ref())?;
    let OptionValue::Str(text) = value else { return None };
    let PyValue::Dict(pairs) = py_literal::parse(&text).ok()? else { return None };
    match pairs.into_iter().next()?.1 {
        PyValue::Int(chat) => Some(ChatRef { chat, thread: None }),
        PyValue::Str(chat) => match TgTarget::parse(&chat) {
            TgTarget::Chat(chat) => Some(chat),
            TgTarget::Username { name, thread } => {
                Some(ChatRef { chat: ctx.transport.resolve_chat(&name).await.ok()?, thread })
            }
            _ => None,
        },
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use rmlx_types::{ChatRef, OptionValue, Role};

    use crate::client::transport::{Callback, Incoming, Message, MessageRef, Sent};
    use crate::dispatch::router::Router;
    use crate::testing::{Harness, OWNER, user};

    const GROUP: ChatRef = ChatRef { chat: -1_001_000_000_001, thread: None };
    const FILE: MessageRef = MessageRef { chat: GROUP, id: 70 };

    async fn press(h: &Harness, from: i64) -> (Vec<i64>, String) {
        let callback = Callback { id: 9, from: user(from), message: FILE, data: "save:copy".into() };
        Router::new().handle(&h.ctx, Incoming::Callback(callback)).await.unwrap().await.unwrap();
        let sent = h.fake.take();
        let copies = sent.iter().filter_map(|s| if let Sent::Copy { at, .. } = s { Some(at.chat.chat) } else { None });
        let said =
            sent.iter().find_map(|s| if let Sent::Answer { rendered, .. } = s { Some(rendered.text()) } else { None });
        (copies.collect(), said.unwrap())
    }

    #[tokio::test]
    async fn a_file_is_saved_only_to_the_pressers_own_pm_or_a_dump_they_may_post_in() {
        for (config, saves) in [("", false), ("SAVE_MSG = true", true)] {
            let h = Harness::new(config).await;
            h.fake.add_message(Message::new(FILE, "movie.mkv"));
            let (owner, other) = (h.actor(OWNER).await, h.actor(77).await);
            assert!(press(&h, 77).await.0.is_empty(), "a stranger saves nothing");
            h.ctx.core.authorize_user(&owner, None, other.user).await.unwrap();
            assert!(h.ctx.core.has_role(&other, None, Role::User).await);
            assert_eq!(press(&h, 77).await.0, if saves { vec![77] } else { vec![] });
            if !saves {
                continue;
            }
            let set = async |key, value| h.ctx.core.set_user_setting(&other, None, key, Some(value)).await.unwrap();
            set("SAVE_MODE", OptionValue::Bool(true)).await;
            assert!(press(&h, 77).await.0.is_empty(), "no dump of their own");
            set("LEECH_DUMP_CHATS", OptionValue::Str("{'a': '-100500|3'}".into())).await;
            let (copies, said) = press(&h, 77).await;
            assert!(copies.is_empty() && said.contains("can't post there"), "not a member there: {said}");
            h.fake.add_member(-100_500, 77);
            assert_eq!(press(&h, 77).await.0, [-100_500]);
            assert_eq!(press(&h, OWNER).await.0, [OWNER], "another user's mode doesn't move theirs");
        }
    }
}
