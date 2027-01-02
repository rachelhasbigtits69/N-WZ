//! `MEDIA_STORE` links. `open`: `/start file_<token>` copies the stored message to anyone but a blocked user,
//! while `gone` says an unknown or expired one doesn't work; `store_press`: the Store button press.

use std::sync::Arc;

use rmlx_engine::access::auth::AuthError;
use rmlx_engine::core::{CoreError, FrontendOp};
use rmlx_types::{ChatRef, OptionValue, Settings};

use crate::client::transport::MessageRef;
use crate::dispatch::handler::{Call, Ctx, Handled, HandlerError, Press, press_not_built};
use crate::ui::render::Rendered;

pub async fn open(ctx: &Ctx, call: &Call, token: &str) -> Result<(), HandlerError> {
    if ctx.config.get("MEDIA_STORE") != Some(OptionValue::Bool(true)) {
        return gone(ctx, call).await;
    }
    match ctx.core.allow(&call.actor, None, FrontendOp::Help).await {
        Ok(_) | Err(CoreError::Auth(AuthError::NoRole)) => {}
        Err(refused) => return Err(refused.into()),
    }
    let (Some(message), Some(user)) = (ctx.core.stored_message(token).await?, &call.message.sender) else {
        return gone(ctx, call).await;
    };
    let from = MessageRef { chat: ChatRef { chat: message.chat, thread: None }, id: message.message };
    ctx.transport.copy(from, ChatRef { chat: user.id, thread: None }, false, true).await?;
    Ok(())
}

async fn gone(ctx: &Ctx, call: &Call) -> Result<(), HandlerError> {
    let answer = Rendered::from(call.tr.get("tg_done.link_gone", &[]));
    ctx.transport.send(call.message.at.chat, Some(call.message.at.id), &answer).await?;
    Ok(())
}

pub fn store_press(ctx: Arc<Ctx>, press: Press) -> Handled {
    press_not_built(ctx, press)
}

#[cfg(test)]
mod tests {
    use rmlx_types::{ChatRef, MsgRef};

    use super::open;
    use crate::client::transport::{Message, MessageRef, Sent};
    use crate::testing::{Harness, OWNER, call};

    #[tokio::test]
    async fn a_blocked_user_gets_no_stored_file_and_a_stranger_does() {
        let h = Harness::new("MEDIA_STORE = true\nBLACKLIST_USERS = \"556\"").await;
        let stored = MessageRef { chat: ChatRef { chat: -1001, thread: None }, id: 7 };
        h.fake.add_message(Message::new(stored, "Movie.mkv"));
        let token = h.ctx.core.store_link(MsgRef { chat: -1001, message: 7 }).await.unwrap();
        assert!(open(&h.ctx, &call(&h, 556, "start", "").await, &token).await.is_err());
        assert!(h.fake.take().is_empty());
        open(&h.ctx, &call(&h, 557, "start", "").await, &token).await.unwrap();
        assert!(matches!(&h.fake.take()[..], [Sent::Copy { .. }]));
    }

    #[tokio::test]
    async fn a_stored_token_copies_its_message_to_the_user_and_a_forged_one_gets_an_answer() {
        let h = Harness::new("").await;
        let stored = MessageRef { chat: ChatRef { chat: -1001, thread: None }, id: 7 };
        h.fake.add_message(Message::new(stored, "Movie.mkv"));
        let token = h.ctx.core.store_link(MsgRef { chat: -1001, message: 7 }).await.unwrap();
        let start = call(&h, OWNER, "start", "").await;
        open(&h.ctx, &start, "0123456789abcdef0123456789abcdef").await.unwrap();
        assert!(matches!(&h.fake.take()[..], [Sent::Send { .. }]), "a dead link is answered");
        open(&h.ctx, &start, &token).await.unwrap();
        let [Sent::Copy { from, at, forward: false, silent: true }] = &h.fake.take()[..] else { panic!() };
        assert_eq!((*from, at.chat.chat), (stored, OWNER));
    }
}
