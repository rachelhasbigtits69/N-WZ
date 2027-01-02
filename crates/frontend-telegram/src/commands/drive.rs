//! The `/count`, `/del`, `/list` and `/gdclean` command and button entry points. `card`: what a command does and an
//! example, from the texts `title`, `how` and `example` under a key; `how`: that card with a button to all commands,
//! the answer to a command sent without what it needs, also in other families.

use std::sync::Arc;

use crate::dispatch::handler::{Call, Ctx, Handled, Press};
use crate::settings::suffix;
use crate::ui::menu::run_button;
use crate::ui::render::{Rendered, Tr};

pub(crate) mod browser;
mod clean;
mod count;
mod delete;
mod list;

pub(crate) fn card(ctx: &Ctx, tr: &Tr, name: &str, key: &str) -> Rendered {
    let command = format!("/{name}{}", suffix(ctx));
    let t = |name: &str| tr.get(&format!("{key}.{name}"), &[("command", &command)]);
    Rendered::title(t("title")).note(t("how")).example(t("example"))
}

pub(crate) fn how(ctx: &Ctx, call: &Call, key: &str) -> Rendered {
    card(ctx, &call.tr, call.name, key).row(run_button(call.tr.get("help.all", &[]), "help"))
}

pub fn count(ctx: Arc<Ctx>, call: Call) -> Handled {
    count::count(ctx, call)
}

pub fn delete(ctx: Arc<Ctx>, call: Call) -> Handled {
    delete::delete(ctx, call)
}

pub fn list(ctx: Arc<Ctx>, call: Call) -> Handled {
    list::list(ctx, call)
}

pub fn gdclean(ctx: Arc<Ctx>, call: Call) -> Handled {
    clean::gdclean(ctx, call)
}

pub fn list_press(ctx: Arc<Ctx>, press: Press) -> Handled {
    list::press(ctx, press)
}

pub fn gdclean_press(ctx: Arc<Ctx>, press: Press) -> Handled {
    clean::press(ctx, press)
}

#[cfg(test)]
mod tests;
