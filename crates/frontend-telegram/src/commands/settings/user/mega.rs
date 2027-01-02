//! The `/usetting` MEGA page's account. `buttons`: Sign out; `page`: shows the page, then again with the account's
//! details; `sentence`: a detail's label in sentence case; `press`: handles its button; `configured`: whether the
//! user's own email and password are set.

use super::value::text;
use super::{Values, View, page};
use crate::dispatch::handler::{HandlerError, Press};
use crate::ui::render::{self, Button, ButtonStyle};

pub(super) fn buttons(v: &View<'_>, values: &Values) -> Vec<Option<Button>> {
    let remove = || v.button(v.t("remove_account"), "mega", "remove").map(|b| b.styled(ButtonStyle::Danger));
    configured(values).then(remove).into_iter().collect()
}

pub(super) async fn page(v: &View<'_>, press: &Press) -> Result<(), HandlerError> {
    super::open_page(v, press, "mega").await?;
    let values = v.values().await?;
    if !configured(&values) {
        return Ok(());
    }
    let rows = match v.ctx.core.mega_details(&v.actor, Some(v.chat)).await {
        Ok(rows) => rows.into_iter().map(|(label, value)| (sentence(&label), value.into())).collect(),
        Err(error) => vec![(v.t("login"), render::error(v.tr, &error).text().into())],
    };
    v.show(press, &page::draw(v, &values, "mega", rows)).await
}

pub(super) fn sentence(label: &str) -> String {
    let mut words = label.split(' ');
    let first = words.next().unwrap_or_default().to_owned();
    words.fold(first, |r, word| format!("{r} {}", word.to_lowercase()))
}

pub(super) async fn press(v: &View<'_>, press: &Press, args: &str) -> Result<(), HandlerError> {
    match args {
        "remove" => {
            let core = &v.ctx.core;
            core.set_user_setting(&v.actor, Some(v.chat), "MEGA_EMAIL", None).await?;
            core.set_user_setting(&v.actor, Some(v.chat), "MEGA_PASSWORD", None).await?;
            v.answer(press, &v.t("removed"), true).await?;
            v.show(press, &page::render(v, &v.values().await?, "mega")).await
        }
        _ => v.answer(press, "", false).await,
    }
}

fn configured(values: &Values) -> bool {
    ["MEGA_EMAIL", "MEGA_PASSWORD"].iter().all(|key| !text(values.own(key)).is_empty())
}

#[cfg(test)]
mod tests;
