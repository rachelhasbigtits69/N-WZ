//! A press on a plugin's button: `press` runs it, answers the toast or alert, then edits, sends or deletes as `Step`
//! says.

use std::sync::Arc;

use rmlx_types::{Action, Command as Plugin};
use tracing::warn;

use super::{PluginError, open_menu, rendered, reply};
use crate::dispatch::handler::{Ctx, HandlerError, Press};
use crate::ui::render::Rendered;

enum Step {
    Edit(Rendered),
    Send(Rendered),
    Delete,
}

pub(in crate::dispatch::router) async fn press(
    ctx: Arc<Ctx>,
    plugin: Arc<dyn Plugin>,
    press: Press,
) -> Result<(), HandlerError> {
    let (id, at, user) = (plugin.id().to_owned(), press.callback.message, press.actor.user);
    let pressed = rmlx_types::Press { actor: press.actor, data: press.callback.data.clone() };
    let planned = async {
        let response = plugin.press(pressed).await?;
        let mut steps = Vec::with_capacity(response.actions.len());
        for action in &response.actions {
            steps.push(match action {
                Action::Edit(reply) => Step::Edit(rendered(&ctx, &*plugin, reply).await?),
                Action::Send(reply) => Step::Send(rendered(&ctx, &*plugin, reply).await?),
                Action::Delete => Step::Delete,
            });
        }
        Ok::<_, PluginError>((response, steps))
    };
    let (response, steps) = match planned.await {
        Ok(planned) => planned,
        Err(error) => {
            warn!(%error, plugin = id, "plugin press");
            let refusal = Rendered::from(press.tr.get(error.key(), &[("plugin", &id)]));
            ctx.transport.answer(press.callback.id, &refusal, true).await?;
            return Ok(());
        }
    };
    let toast = Rendered::from(response.toast.unwrap_or_default());
    ctx.transport.answer(press.callback.id, &toast, response.alert).await?;
    let command = if steps.iter().all(|s| matches!(s, Step::Edit(_))) {
        None
    } else {
        ctx.transport.messages(at.chat.chat, &[at.id]).await?.pop().flatten().and_then(|m| m.reply).map(|m| m.at)
    };
    let close = matches!(steps[..], [Step::Delete]);
    for step in steps {
        match step {
            Step::Edit(r) => {
                ctx.transport.edit(at, &r).await?;
                open_menu(&ctx, at, &id, user, &r);
            }
            Step::Send(r) => open_menu(&ctx, reply::send(&ctx, command.unwrap_or(at), &r).await?, &id, user, &r),
            Step::Delete => {
                ctx.menus.close(at.chat.chat, at.id);
                ctx.transport.delete(at).await?;
                if close
                    && let Some(command) = command
                    && let Err(error) = ctx.transport.delete(command).await
                {
                    warn!(%error, plugin = id, "plugin close");
                }
            }
        }
    }
    Ok(())
}
