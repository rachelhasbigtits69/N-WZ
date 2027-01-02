//! The file hosts page's choice of hosts. `current`, `chosen`: the selected hosts, for people and as stored; `render`:
//! the choice screen; `press`: turns a host on or off, never removing the last one.

use rmlx_types::OptionValue;

use super::View;
use super::value::text;
use crate::dispatch::handler::{HandlerError, Press};
use crate::ui::menu::grid;
use crate::ui::render::Rendered;

pub(super) fn current(v: &View<'_>, value: Option<&OptionValue>) -> String {
    chosen(value).iter().map(|host| name(v, host)).collect::<Vec<_>>().join(", ")
}

fn name(v: &View<'_>, host: &str) -> String {
    v.maybe(&format!("page.{host}")).unwrap_or_else(|| capitalize(host))
}

fn capitalize(name: &str) -> String {
    let mut chars = name.chars();
    chars.next().map_or_else(String::new, |c| c.to_uppercase().chain(chars.flat_map(char::to_lowercase)).collect())
}

fn chosen(value: Option<&OptionValue>) -> Vec<String> {
    text(value).split(',').map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned).collect()
}

fn render(v: &View<'_>, chosen: &[String]) -> Rendered {
    let hosts = v.ctx.core.upload_hosts();
    let buttons =
        hosts.iter().filter_map(|host| Some(v.button(name(v, host), "uph", host)?.toggle(chosen.contains(host))));
    let r = Rendered::title(v.t("page.uphoster")).about(v.tr.get("tg_uphoster.select", &[]));
    v.foot(grid(r, buttons.collect(), 2), "page", "uphoster")
}

pub(super) async fn press(v: &View<'_>, press: &Press, args: &str) -> Result<(), HandlerError> {
    let mut hosts = chosen(v.values().await?.shown("UPHOSTER_SERVICE"));
    if hosts.is_empty() {
        hosts.push("gofile".into());
    }
    if hosts.iter().any(|h| h == args) || v.ctx.core.upload_hosts().iter().any(|h| h == args) {
        match hosts.iter().position(|h| h == args) {
            Some(_) if hosts.len() == 1 => return v.answer(press, &v.tr.get("tg_uphoster.last", &[]), true).await,
            Some(at) => drop(hosts.remove(at)),
            None => hosts.push(args.to_owned()),
        }
        let joined = OptionValue::Str(hosts.join(","));
        v.ctx.core.set_user_setting(&v.actor, Some(v.chat), "UPHOSTER_SERVICE", Some(joined)).await?;
    }
    v.answer(press, "", false).await?;
    v.show(press, &render(v, &hosts)).await
}
