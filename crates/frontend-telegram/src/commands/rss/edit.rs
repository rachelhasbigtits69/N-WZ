//! Editing a feed the presser already has. `edit`: takes a new command or filters, sending no confirmation.

use rmlx_engine::core::rss::line::{self, EditError};

use crate::dispatch::handler::{Ctx, HandlerError, Press};
use crate::ui::render::Rendered;

use super::{any_subs, ask, back_row, menu, prompt, text};

pub(crate) async fn edit(ctx: &Ctx, press: &Press) -> Result<(), HandlerError> {
    let (tr, id, chat) = (&press.tr, press.callback.from.id, press.callback.message.chat);
    if !any_subs(ctx, press, false).await? {
        return Ok(());
    }
    let page = prompt(tr, "edit").fields(text::options(tr)).row(back_row(tr, id));
    ctx.transport.edit(press.callback.message, &page).await?;
    let Some(message) = ask::ask(ctx, press).await? else { return Ok(()) };
    let mut edits = Vec::new();
    for (index, line) in line::edits(&message.text).into_iter().enumerate() {
        match line {
            Err(EditError::Format(line)) => {
                let wrong = Rendered::title(tr.get("tg_rss.edit_usage", &[])).plain("\n").code(line);
                ctx.reply(&message, &wrong).await?;
            }
            Err(EditError::TooBig) => {
                ctx.reply(&message, &Rendered::title(text::too_big(tr, index + 1))).await?;
            }
            Ok(edit) => edits.push(edit),
        }
    }
    let done = ctx.core.rss_edit(&press.actor, Some(chat), edits).await?;
    for _ in done.iter().filter(|done| !**done) {
        ctx.reply(&message, &Rendered::title(tr.get("tg_rss.get_title", &[]))).await?;
    }
    menu::update(ctx, press).await?;
    Ok(())
}
