//! The owner's approve, enable, disable, update and uninstall behind a Yes/No, effective at `/restart`. `confirm`:
//! asks Yes or No; `press`: acts, approve also enabling; `update`: a new permission leaves it disabled until approved.

use super::install::{card, installed};
use super::{Viewer, after, answer, colour, key, keyed, list, rejected, show, why};
use crate::dispatch::handler::{HandlerError, Press};
use crate::ui::render::{ButtonStyle, Rendered};

pub(super) fn confirm(v: &Viewer<'_>, name: &str) -> Rendered {
    let r = Rendered::title(v.ta("confirm_title", &[("name", name)])).note(v.t("confirm"));
    let remove = colour(key(v.t("uninstall"), "rm", name), ButtonStyle::Danger);
    keyed(r, [remove, key(v.t("no"), "view", name)])
}

pub(super) async fn press(v: &Viewer<'_>, press: &Press) -> Result<(), HandlerError> {
    let (name, chat, core) = (press.data.args(), Some(v.chat), &v.ctx.core);
    let named = |key: &str| v.ta(key, &[("name", name)]);
    let (said, next) = match press.data.action() {
        "on" => {
            core.plugins_enable(&v.actor, chat, name).await?;
            (named("enabled_toast"), "view")
        }
        "off" => {
            core.plugins_disable(&v.actor, chat, name).await?;
            (named("disabled_toast"), "view")
        }
        "approve" => {
            core.plugins_approve(&v.actor, chat, name).await?;
            core.plugins_enable(&v.actor, chat, name).await?;
            (named("approved_toast"), "view")
        }
        "rm" => {
            core.plugins_uninstall(&v.actor, chat, name).await?;
            (named("removed"), "list")
        }
        _ => return update(v, press, name).await,
    };
    answer(v, press, &said, next == "list").await?;
    show(v, press, &super::view(v, next, name).await?).await
}

async fn update(v: &Viewer<'_>, press: &Press, name: &str) -> Result<(), HandlerError> {
    answer(v, press, &v.t("fetching"), false).await?;
    show(v, press, &v.ta("downloading", &[("name", name)]).into()).await?;
    let rendered = match v.ctx.core.plugins_update(&v.actor, Some(v.chat), name).await {
        Ok(new) if new.asks.iter().any(|a| !a.granted) => after(installed(v, &new), card(v, &new)),
        Ok(new) => after(installed(v, &new), list::plugin(v, name).await?),
        Err(error) => rejected(v, &why(v, &error), list::plugin(v, name).await?),
    };
    show(v, press, &rendered).await
}
