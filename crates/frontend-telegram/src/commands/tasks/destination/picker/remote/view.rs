//! The remote picker's pages. `page`: folder items; `accounts_page`, `roots_page`, `no_drives`: the other screens;
//! `transfer`, `closes`, `default_line`, `rclone_path`: their words; `footer`, `cancel`, `back_or_cancel`: buttons.

use std::time::SystemTime;

use super::{Account, Asker, Source, State};
use crate::commands::drive::browser::{PAGE, PickPage, button, row};
use crate::settings::text_setting;
use crate::ui::card::facts;
use crate::ui::render::{Button, ButtonStyle, Rendered, Tr};

fn text(tr: &Tr, key: &str) -> String {
    tr.get(&format!("tg_drive.pick.{key}"), &[])
}

pub(super) async fn page(by: &Asker<'_>, state: &State) -> Rendered {
    let t = |key| Rendered::from(text(by.tr, key));
    let account = t(state.source.account_name(state.account));
    let showing = (t("item_type"), t(if state.files { "showing_files" } else { "showing_folders" }));
    let code = |text: &str| Rendered::new().code(text);
    let id = || state.browsing.id.strip_prefix(state.source.prefix(state.account)).unwrap_or(&state.browsing.id);
    let middle = Rendered::new();
    let middle = match state.source {
        Source::Drive => middle.fields([(t("current_path"), code(&state.browsing.path()))]).fields([
            showing,
            (t("current_id"), code(id())),
            (t("token_path"), account),
        ]),
        Source::Rclone => middle
            .fields([(t("current_path"), code(&rclone_path(state)))])
            .fields([showing, (t("config_path"), account)]),
    };
    let default = if state.upload { default_line(by, state).await } else { None };
    let page =
        PickPage { upload: state.upload, default, middle, area: state.source.area(), footer: footer(by.tr, state) };
    state.browsing.pick_page(by.tr, page, by.now)
}

async fn default_line(by: &Asker<'_>, state: &State) -> Option<String> {
    let setting = state.source.setting();
    let bots = || text_setting(&*by.ctx.config, setting);
    let id = match state.source {
        Source::Drive => {
            let user = by.ctx.config.user(by.actor.user).await.ok()?;
            text_setting(&user, setting).or_else(bots)?
        }
        Source::Rclone => return Some(by.tr.get("tg_drive.pick.default_rclone", &[("id", &bots()?)])),
    };
    let named = [Account::Mine, Account::Owner, Account::Service]
        .into_iter()
        .find_map(|account| Some((account, id.strip_prefix(state.source.prefix(account))?)));
    let name = named.map_or_else(String::new, |(account, _)| text(by.tr, state.source.account_name(account)));
    let id = named.map_or(id.as_str(), |(_, bare)| bare);
    Some(facts([by.tr.get("tg_drive.pick.default_gdrive", &[("id", id)]), name]))
}

fn rclone_path(state: &State) -> String {
    let Some((root, folders)) = state.browsing.parents.split_first() else { return state.browsing.id.clone() };
    let path = folders.iter().map(|p| p.name.as_str()).collect::<Vec<_>>().join("/");
    format!("{}:{path}", root.name)
}

fn footer(tr: &Tr, state: &State) -> Vec<Button> {
    let mut buttons = Vec::new();
    let add = |buttons: &mut Vec<Button>, key, action, args| {
        buttons.extend(button(text(tr, key), state.source.area(), action, args));
    };
    if state.browsing.items.len() > PAGE {
        add(&mut buttons, "previous", "pre", "");
        add(&mut buttons, "next", "nex", "");
    }
    if !state.upload {
        let to = if state.files { "folders" } else { "files" };
        add(&mut buttons, to, "itype", to);
    }
    if state.upload || !state.browsing.items.is_empty() {
        let choose = button(text(tr, "choose_current"), state.source.area(), "cur", "");
        buttons.extend(choose.map(|b| b.styled(ButtonStyle::Primary)));
    }
    if state.upload {
        add(&mut buttons, "set_default", "def", "");
    }
    let (below, many) = (state.browsing.parents.len() > 1, state.roots.len() > 1);
    let back = match state.source {
        Source::Drive => below && many,
        Source::Rclone => below || many,
    };
    if back || state.has_both() {
        add(&mut buttons, "back", "back", "pa");
    }
    if below {
        add(&mut buttons, "back_to_root", "root", "");
    }
    buttons.extend(cancel(tr, state));
    buttons
}

pub(super) fn accounts_page(tr: &Tr, state: &State, now: SystemTime) -> Rendered {
    let (title, owner, mine) = match state.source {
        Source::Drive => ("choose_token", "owner_token", "my_token"),
        Source::Rclone => ("choose_config", "owner_config", "my_config"),
    };
    let mut rendered = Rendered::title(text(tr, title)).about(transfer(tr, state)).note(closes(tr, state, now));
    let accounts =
        [(Account::Owner, "owner", owner), (Account::Service, "sa", "service_accounts"), (Account::Mine, "user", mine)];
    let buttons = accounts
        .into_iter()
        .filter(|(account, ..)| state.has(*account))
        .map(|(_, action, label)| (label, action))
        .filter_map(|(label, action)| button(text(tr, label), state.source.area(), action, ""))
        .chain(cancel(tr, state))
        .collect::<Vec<_>>();
    for two in buttons.chunks(2) {
        row(&mut rendered, two.to_vec());
    }
    rendered
}

pub(super) fn roots_page(tr: &Tr, state: &State, now: SystemTime) -> Rendered {
    let (title, account) = match state.source {
        Source::Drive => ("choose_drive", "token_path"),
        Source::Rclone => ("choose_remote", "config_path"),
    };
    let name = text(tr, state.source.account_name(state.account));
    let mut rendered = Rendered::title(text(tr, title))
        .about(transfer(tr, state))
        .note(closes(tr, state, now))
        .fields([(text(tr, account), name)]);
    let action = state.source.root_action();
    let roots = state.roots.iter().enumerate();
    let roots = roots
        .map(|(at, root)| button(root.name.clone(), state.source.area(), action, &at.to_string()))
        .collect::<Vec<_>>();
    for two in roots.chunks(2) {
        row(&mut rendered, two.iter().flatten().cloned().collect());
    }
    row(&mut rendered, back_or_cancel(tr, state));
    rendered
}

pub(super) fn no_drives(tr: &Tr, state: &State) -> Rendered {
    let mut rendered = Rendered::from(text(tr, "no_sa_drives"));
    row(&mut rendered, back_or_cancel(tr, state));
    rendered
}

fn transfer(tr: &Tr, state: &State) -> String {
    text(tr, if state.upload { "upload" } else { "download" })
}

fn closes(tr: &Tr, state: &State, now: SystemTime) -> String {
    tr.get("tg_drive.pick.timeout", &[("time", &state.browsing.remaining(now))])
}

fn cancel(tr: &Tr, state: &State) -> Option<Button> {
    let button = button(text(tr, "cancel"), state.source.area(), "cancel", "")?;
    Some(button.styled(ButtonStyle::Danger))
}

fn back_or_cancel(tr: &Tr, state: &State) -> Vec<Button> {
    let (area, to) = (state.source.area(), state.source.root_action());
    let back = state.has_both().then(|| button(text(tr, "back"), area, "back", to)).flatten();
    back.into_iter().chain(cancel(tr, state)).collect()
}
