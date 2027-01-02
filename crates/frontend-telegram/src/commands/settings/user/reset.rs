//! Reset All for `/usetting`. `ask`: the confirm screen; `answer`: on yes, removes every own setting and file.

use super::{View, page};
use crate::commands::settings::session;
use crate::dispatch::handler::{HandlerError, Press};
use crate::ui::render::{ButtonStyle, Rendered};

pub(super) async fn ask(v: &View<'_>, press: &Press) -> Result<(), HandlerError> {
    v.answer(press, "", false).await?;
    let yes = v.button(v.t("yes"), "reset_all", "yes").map(|b| b.styled(ButtonStyle::Danger));
    let r = Rendered::title(v.t("reset_title")).note(v.t("reset_sure"));
    let r = r.row(yes.into_iter().chain(v.button(v.t("no"), "reset_all", "no")));
    v.show(press, &v.foot(r, "page", "main")).await
}

pub(super) async fn answer(v: &View<'_>, press: &Press, yes: bool) -> Result<(), HandlerError> {
    if yes {
        v.answer(press, &v.t("reset_all_done"), true).await?;
        v.ctx.core.reset_user(&v.actor, Some(v.chat), v.actor.user).await?;
        session::forget(v.ctx, &v.actor);
    } else {
        v.answer(press, &v.t("reset_cancelled"), true).await?;
    }
    v.show(press, &page::render(v, &v.values().await?, "main")).await
}
