//! `/gdclean`'s messages. `picker_page`: the category choice prompt; `page`: the browser's folder listing; `confirm`:
//! asks before deleting an entry; `failed`: why the browser closed; `account`: whose account the page names.

use std::time::SystemTime;

use rmlx_types::{Entry, OptionValue, Settings};

use super::super::browser::{Browser, PAGE, button, entry_label, row};
use super::PICK;
use crate::ui::card::facts;
use crate::ui::format::{size, time};
use crate::ui::render::{ButtonStyle, Rendered, Tr};

pub(super) fn picker_page(tr: &Tr, cats: &[(String, String)], picked: usize, start: bool) -> Rendered {
    let t = |key: &str| tr.get(&format!("tg_drive.clean.{key}"), &[]);
    let chosen = cats.get(picked).map_or_else(String::new, |(name, _)| name.clone());
    let mut rendered = Rendered::title(t("title"))
        .note(t("picker"))
        .fields([(t("picker_category"), chosen), (t("timeout"), time(PICK.as_secs()))]);
    let buttons: Vec<_> = cats
        .iter()
        .enumerate()
        .filter_map(|(at, (name, _))| {
            Some(button(name.clone(), "gdclean", "cat", &at.to_string())?.toggle(at == picked))
        })
        .collect();
    for two in buttons.chunks(2) {
        row(&mut rendered, two.to_vec());
    }
    let start = if start { button(t("start"), "gdclean", "cstart", "") } else { None };
    let start = start.map(|b| b.styled(ButtonStyle::Primary));
    row(
        &mut rendered,
        start
            .into_iter()
            .chain(button(t("cancel"), "gdclean", "ccancel", "").map(|b| b.styled(ButtonStyle::Danger)))
            .collect(),
    );
    rendered
}

pub(super) fn page(tr: &Tr, browsing: &Browser, bot: &dyn Settings, now: SystemTime) -> Rendered {
    let t = |key: &str| tr.get(&format!("tg_drive.clean.{key}"), &[]);
    let (n, start) = (browsing.items.len(), browsing.iter_start);
    let items = tr.get("tg_drive.clean.items", &[("n", &n.to_string())]);
    let closes = tr.get("tg_drive.clean.closes", &[("time", &browsing.remaining(now))]);
    let id = browsing.id.split_once(':').map_or(browsing.id.as_str(), |(_, id)| id);
    let account = tr.get(&format!("tg_drive.pick.{}", account(&browsing.id, bot)), &[]);
    let mut rendered = Rendered::title(t("title"))
        .plain("\n")
        .code(browsing.path())
        .note(facts([items, closes]))
        .fields([(t("current_id"), Rendered::new().code(id)), (t("token_path"), account.into())]);
    row(&mut rendered, browsing.header("gdclean"));
    for (at, entry) in browsing.items[start..(start + PAGE).min(n)].iter().enumerate() {
        let at = (start + at).to_string();
        let shown = button(entry_label(entry), "gdclean", if entry.folder { "open" } else { "info" }, &at);
        row(&mut rendered, shown.into_iter().chain(button(t("delete"), "gdclean", "del", &at)).collect());
    }
    for buttons in browsing.footer(tr, "gdclean") {
        row(&mut rendered, buttons);
    }
    row(&mut rendered, button(tr.get("menu.close", &[]), "gdclean", "cancel", "").into_iter().collect());
    rendered
}

pub(super) fn confirm(tr: &Tr, entry: &Entry) -> Rendered {
    let t = |key: &str| tr.get(&format!("tg_drive.clean.{key}"), &[]);
    let mut rendered = Rendered::title(t(if entry.folder { "confirm_folder" } else { "confirm_file" }))
        .plain("\n")
        .code(entry.name.clone())
        .note(facts([entry.size.map_or_else(String::new, size), t("forever")]));
    let yes = button(t("yes"), "gdclean", "confirm", "").map(|b| b.styled(ButtonStyle::Danger));
    let no = button(t("no"), "gdclean", "cancel_del", "");
    row(&mut rendered, yes.into_iter().chain(no).collect());
    rendered
}

pub(super) fn failed(tr: &Tr, error: String) -> Rendered {
    Rendered::title(tr.get("tg_drive.clean.error", &[])).note(error)
}

fn account(id: &str, bot: &dyn Settings) -> &'static str {
    let services = || matches!(bot.get("USE_SERVICE_ACCOUNTS"), Some(OptionValue::Bool(true)));
    match id.split_once(':').map(|(prefix, _)| prefix) {
        Some("mtp") => "my_token",
        Some("sa") => "service_accounts",
        None if services() => "service_accounts",
        _ => "owner_token",
    }
}
