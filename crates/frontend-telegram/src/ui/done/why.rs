//! The Why? button under a failure. `Whys`: stored failures; `failed`: adds the button when AI is on; `why_press`:
//! explains once, owner only.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use rmlx_engine::core::tasks::TaskInfo;
use rmlx_types::{Failure, Origin};

use super::{stopped, stopped_head};
use crate::client::transport::MessageRef;
use crate::commands::ai;
use crate::dispatch::callback::{Data, Menu};
use crate::dispatch::handler::{Ctx, Handled, HandlerError, Press};
use crate::ui::render::{Button, ButtonStyle, Rendered};
use crate::ui::unfinished::safe;

const KEPT: usize = 256;
const LIFE: Duration = Duration::from_secs(86_400);

#[derive(Debug, Default)]
pub struct Whys(Mutex<VecDeque<(MessageRef, Failure, Rendered)>>);

impl Whys {
    fn put(&self, at: MessageRef, failure: Failure, plain: Rendered) {
        let mut kept = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if kept.len() == KEPT {
            kept.pop_front();
        }
        kept.push_back((at, failure, plain));
    }

    fn take(&self, at: MessageRef) -> Option<(Failure, Rendered)> {
        let mut kept = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let i = kept.iter().position(|(m, ..)| *m == at)?;
        kept.remove(i).map(|(_, failure, plain)| (failure, plain))
    }
}

pub(super) async fn failed(
    ctx: &Ctx,
    task: &TaskInfo,
    key: &str,
    args: &[(String, String)],
    (stage, text): (&str, String),
) -> Result<(), HandlerError> {
    let Some((chat, message)) = task.origin.telegram() else { return Ok(()) };
    let tr = ctx.tr(task.owner).await;
    let plain = stopped::render(&tr, &stopped_head(ctx, task).await, stage, text);
    let why = match Data::new("why", "go", &task.id.0.to_string()) {
        Ok(data) if !safe(ctx, chat.chat) && ai::on_for(ctx, task.owner).await => Some(data),
        _ => None,
    };
    let Some(data) = why else {
        super::late::send(ctx, chat, Some(message), &plain).await?;
        return Ok(());
    };
    let rendered = plain.clone().row([Button::callback(tr.get("tg_ai.why", &[]), data).styled(ButtonStyle::Primary)]);
    let at = super::late::send_or(ctx, chat, Some(message), &rendered, &plain).await?;
    let menu = Menu { area: "why", owner: Some(task.owner), expires: ctx.clock.now() + LIFE };
    ctx.menus.open(at.chat.chat, at.id, menu);
    ctx.why.put(at, Failure { task: task.id, key: key.to_owned(), args: args.to_vec() }, plain);
    Ok(())
}

pub fn why_press(ctx: Arc<Ctx>, press: Press) -> Handled {
    Box::pin(async move {
        let at = press.callback.message;
        ctx.menus.close(at.chat.chat, at.id);
        ctx.transport.answer(press.callback.id, &Rendered::new(), false).await?;
        let (Some(crate::commands::ai::Ai(assistant)), Some((failure, plain))) = (&ctx.assistant, ctx.why.take(at))
        else {
            return Ok(());
        };
        ctx.transport.edit(at, &plain).await?;
        let origin = Origin::Telegram { chat: at.chat, message: at.id };
        ai::respond(&ctx, at, async { assistant.explain(&press.actor, &origin, failure).await }).await;
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use rmlx_testkit::FakeAssistant;
    use rmlx_types::{OptionValue, Reply};

    use super::why_press;
    use crate::client::transport::Sent;
    use crate::dispatch::callback::CallbackError;
    use crate::testing::{CHAT, OWNER, harness, press, run, sent, submit};
    use crate::ui::done::run as done;
    use crate::ui::render::Action;

    #[tokio::test]
    async fn a_failure_offers_why_only_when_ai_is_on_and_only_the_owner_gets_the_explanation() {
        let fake = Arc::new(FakeAssistant::new(vec![Reply { text: "The link is dead.".into(), ..Reply::default() }]));
        let h = harness("AI_PROVIDER = \"claude\"").await.with_assistant(fake.clone());
        let owner = h.actor(OWNER).await;
        let stop = tokio_util::sync::CancellationToken::new();
        let running = tokio::spawn({
            let (ctx, stop, events) = (Arc::clone(&h.ctx), stop.clone(), h.ctx.core.events());
            async move { done(&ctx, events, &stop).await }
        });
        let stopped = || async {
            loop {
                let all = h.fake.take();
                if let Some(s) =
                    all.iter().find(|s| matches!(s, Sent::Send { rendered, .. } if rendered.text().contains("Stopped")))
                {
                    let (at, rendered) = sent(s);
                    return (*at, rendered.clone());
                }
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        };
        submit(&h, owner, CHAT, 4, "magnet:fail").await;
        assert!(stopped().await.1.keyboard().is_empty(), "AI is off for the user");
        h.ctx.core.set_user_setting(&owner, None, "AI_ENABLED", Some(OptionValue::Bool(true))).await.unwrap();
        submit(&h, owner, CHAT, 5, "magnet:fail").await;
        let (at, rendered) = stopped().await;
        let Action::Callback(data) = &rendered.keyboard()[0][0].action else { panic!() };
        let data = data.to_string();
        assert!(matches!(press(&h, 555, at, &data).await, Err(CallbackError::NotYours)));
        assert!(fake.explained().is_empty());
        run(&h.ctx, why_press, press(&h, OWNER, at, &data).await.unwrap()).await;
        assert_eq!(fake.explained()[0].key, "prompt.timeout");
        let edited = h.fake.take().into_iter().find_map(|s| match s {
            Sent::Edit { message, rendered } if message == at => Some(rendered),
            _ => None,
        });
        assert!(edited.is_some_and(|r| r.keyboard().is_empty() && r.text().contains("Stopped")), "the button is gone");
        stop.cancel();
        running.await.unwrap();
    }
}
