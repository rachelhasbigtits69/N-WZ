//! A card: a prompt owned by a user rather than a task, which only that user may answer. `show`: sends it to the chat,
//! or the user's PM when there is none, as plain text.

use std::collections::HashMap;
use std::sync::Arc;

use rmlx_types::{ChatRef, Prompt, PromptId, UserId};
use tracing::warn;

use super::{MENU_LIFE, render};
use crate::client::transport::MessageRef;
use crate::dispatch::callback::Menu;
use crate::dispatch::handler::Ctx;

pub(super) async fn show(
    ctx: &Arc<Ctx>,
    user: UserId,
    chat: Option<ChatRef>,
    id: PromptId,
    prompt: &Prompt,
    shown: &mut HashMap<PromptId, MessageRef>,
) {
    let to = match chat {
        Some(chat) => Some(chat),
        None => ctx.core.telegram_id(user).await.ok().flatten().map(|chat| ChatRef { chat, thread: None }),
    };
    let Some(to) = to else { return warn!("a card has no chat to go to") };
    let rendered = render(&ctx.tr(user).await, id, prompt);
    match ctx.transport.send(to, None, &rendered).await {
        Ok(at) => {
            let menu = Menu { area: "prompt", owner: Some(user), expires: ctx.clock.now() + MENU_LIFE };
            ctx.menus.open(at.chat.chat, at.id, menu);
            shown.insert(id, at);
        }
        Err(error) => warn!(%error, "a card wasn't sent"),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::Arc;

    use rmlx_types::{Event, Prompt};

    use super::super::prompt_press;
    use super::show;
    use crate::client::transport::Sent;
    use crate::dispatch::callback::CallbackError;
    use crate::testing::{CHAT, Harness, OWNER, press, sent};
    use crate::ui::render::Kind;

    #[tokio::test]
    async fn only_the_cards_user_answers_it_and_the_diff_is_plain_text_and_a_chatless_card_goes_to_the_pm() {
        let h = Harness::new("").await;
        let owner = h.actor(OWNER).await;
        let mut events = h.ctx.core.events();
        let diff = "+ /mirror http://x.example/?a=<b>1</b> -n <i>y</i>";
        let card = Prompt::Confirm { key: "ai.card_submit".into(), diff: Some(diff.into()) };
        let asking = tokio::spawn({
            let (ctx, card) = (Arc::clone(&h.ctx), card.clone());
            async move { ctx.core.confirm(&owner, Some(CHAT), card).await }
        });
        let (user, id, shown) = loop {
            if let Event::UserPrompt { user, id, prompt, .. } = &*events.recv().await.unwrap() {
                break (*user, *id, prompt.clone());
            }
        };
        let mut cards = HashMap::new();
        show(&h.ctx, user, Some(CHAT), id, &shown, &mut cards).await;
        let posted = h.fake.take();
        let (at, rendered) = sent(posted.last().unwrap());
        assert!(rendered.text().contains(diff));
        assert!(rendered.entities().iter().all(|e| matches!(e.kind, Kind::Pre(_))), "the diff is text, not markup");

        let yes = format!("prompt:cf:{}:1", id.0);
        assert!(matches!(press(&h, 555, *at, &yes).await, Err(CallbackError::NotYours)));
        assert!(!asking.is_finished(), "a stranger's press answers nothing");
        let owners = press(&h, OWNER, *at, &yes).await.unwrap();
        prompt_press(Arc::clone(&h.ctx), owners).await.unwrap();
        assert!(asking.await.unwrap().unwrap());

        show(&h.ctx, user, None, id, &shown, &mut cards).await;
        assert!(h.fake.take().iter().any(|s| matches!(s, Sent::Send { at, .. } if at.chat.chat == OWNER)));
    }
}
