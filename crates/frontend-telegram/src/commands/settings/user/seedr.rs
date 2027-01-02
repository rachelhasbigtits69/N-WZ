//! The `/usetting` Seedr page's account. `buttons`: Empty Seedr and Sign out; `page`: shows the page, then again with
//! the account's details; `press`: handles its buttons, asking once before the account is emptied; `configured`:
//! whether the user's own email and password are set.

use super::mega::sentence;
use super::value::text;
use super::{Values, View, page};
use crate::dispatch::handler::{HandlerError, Press};
use crate::ui::render::{self, Button, ButtonStyle, Rendered};

pub(super) fn buttons(v: &View<'_>, values: &Values) -> Vec<Option<Button>> {
    if !configured(values) {
        return Vec::new();
    }
    let red = |text: &str, args: &str| v.button(v.t(text), "seedr", args).map(|b| b.styled(ButtonStyle::Danger));
    vec![red("clear_storage", "clear"), red("remove_account", "remove")]
}

pub(super) async fn page(v: &View<'_>, press: &Press) -> Result<(), HandlerError> {
    super::open_page(v, press, "seedr").await?;
    let values = v.values().await?;
    if !configured(&values) {
        return Ok(());
    }
    let rows = match v.ctx.core.seedr_details(&v.actor, Some(v.chat)).await {
        Ok(details) => details.into_iter().map(|(label, value)| (sentence(&label), value.into())).collect(),
        Err(error) => vec![(v.t("login"), render::error(v.tr, &error).text().into())],
    };
    v.show(press, &page::draw(v, &values, "seedr", rows)).await
}

pub(super) async fn press(v: &View<'_>, press: &Press, args: &str) -> Result<(), HandlerError> {
    let values = v.values().await?;
    let configured = configured(&values);
    match args {
        "clear" => {
            v.answer(press, "", false).await?;
            let yes = v.button(v.t("clear_storage"), "seedr", "wipe").map(|b| b.styled(ButtonStyle::Danger));
            let page = Rendered::title(v.t("clear_storage")).note(v.t("clear_sure"));
            v.show(press, &page.row(yes.into_iter().chain(v.button(v.t("no"), "page", "seedr")))).await
        }
        "wipe" => {
            let answer = if configured {
                match v.ctx.core.seedr_clear(&v.actor, Some(v.chat)).await {
                    Ok((torrents, folders)) => {
                        press.tr.get("tg_seedr.cleared", &[("t", &torrents.to_string()), ("f", &folders.to_string())])
                    }
                    Err(error) => press
                        .tr
                        .get("tg_seedr.failed", &[("error", &render::error(v.tr, &error).text())])
                        .chars()
                        .take(180)
                        .collect(),
                }
            } else {
                String::new()
            };
            v.answer(press, &answer, configured).await?;
            v.show(press, &page::render(v, &values, "seedr")).await
        }
        "remove" => {
            let core = &v.ctx.core;
            core.set_user_setting(&v.actor, Some(v.chat), "SEEDR_EMAIL", None).await?;
            core.set_user_setting(&v.actor, Some(v.chat), "SEEDR_PASSWORD", None).await?;
            v.answer(press, &v.t("removed"), true).await?;
            v.show(press, &page::render(v, &v.values().await?, "seedr")).await
        }
        _ => v.answer(press, "", false).await,
    }
}

fn configured(values: &Values) -> bool {
    ["SEEDR_EMAIL", "SEEDR_PASSWORD"].iter().all(|key| !text(values.own(key)).is_empty())
}

#[cfg(test)]
mod tests;
