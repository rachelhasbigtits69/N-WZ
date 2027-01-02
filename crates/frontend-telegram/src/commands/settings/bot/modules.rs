//! The features and limits pages: the `DISABLE_*` switches and the limits, skipping undeclared keys. `switches`,
//! `limits`, `active`, `counts`, `declared`, `page_of`: what is listed and set; `switches_page`, `limits_page`: render
//! the pages; `press`: toggles and navigation, saying when a switch works only after a restart.

use rmlx_types::pages::{LIMITS, ON_OFF, RESTART};
use rmlx_types::{OptionValue, Settings, settings};

use super::{PER_PAGE, View, answer, footer, key, keyed, pager, refusal, text};
use crate::dispatch::handler::{HandlerError, Press};
use crate::ui::render::Rendered;

fn declared(key: &str) -> bool {
    settings().iter().any(|s| s.key == key)
}

fn switches() -> impl Iterator<Item = &'static str> {
    ON_OFF.iter().copied().filter(|k| declared(k))
}

fn limits() -> Vec<(&'static str, &'static str)> {
    LIMITS.iter().copied().filter(|(k, _)| declared(k)).collect()
}

pub(super) fn page_of(key: &str) -> usize {
    limits().iter().position(|(k, _)| *k == key).unwrap_or(0) / PER_PAGE * PER_PAGE
}

fn on(v: &View<'_>, key: &str) -> bool {
    v.ctx.config.get(key) != Some(OptionValue::Bool(true))
}

fn active(v: &View<'_>) -> Vec<(String, String)> {
    let set = |key: &str| {
        v.ctx.config.get(key).filter(|n| !matches!(n, OptionValue::Int(0)) && *n != OptionValue::Float(0.0))
    };
    let row = |(key, unit): (&str, &str)| Some((v.t(&format!("limit.{key}")), format!("{}{unit}", text(&set(key)?))));
    limits().into_iter().filter_map(row).collect()
}

pub(super) fn counts(v: &View<'_>) -> [(String, String); 2] {
    let of = |count: usize, total: usize| v.ta("of", &[("count", &count.to_string()), ("total", &total.to_string())]);
    let features = of(switches().filter(|key| on(v, key)).count(), switches().count());
    [(v.t("features_on"), features), (v.t("limits_set"), of(active(v).len(), limits().len()))]
}

fn switches_page(v: &View<'_>) -> Rendered {
    let keys = switches().map(|name| {
        let (label, on) = (v.t(&format!("switch.{name}")), on(v, name));
        key(label, "tog", &format!("{name}:{}", if on { "on" } else { "off" })).map(|b| b.toggle(on))
    });
    footer(v, keyed(Rendered::title(v.t("features")), keys), "root", "")
}

fn limits_page(v: &View<'_>, start: usize) -> Rendered {
    let (all, active) = (limits(), active(v));
    let r = Rendered::title(v.t("limits")).note(v.t("limits_hint"));
    let r = if active.is_empty() { r.note(v.t("no_limits")) } else { r.fields(active) };
    let r = r.plain("\n").blockquote(v.t("limits_how"), true);
    let shown = all.iter().skip(start).take(PER_PAGE);
    let r = keyed(r, shown.map(|(name, _)| key(v.t(&format!("limit.{name}")), "key", name)));
    footer(v, pager(r, start, all.len(), "lim", &start.to_string(), str::to_owned), "root", "")
}

pub(super) async fn press(v: &View<'_>, press: &Press) -> Result<(), HandlerError> {
    answer(v, press, "", false).await?;
    let (action, args) = (press.data.action(), press.data.args());
    let rendered = match action {
        "onoff" => switches_page(v),
        "lim" => limits_page(v, args.parse().unwrap_or(0)),
        _ => {
            let (key, flag) = args.split_once(':').unwrap_or((args, ""));
            if !switches().any(|k| k == key) {
                return Ok(());
            }
            let on = Some(OptionValue::Bool(flag == "on"));
            match v.ctx.core.set_bot_setting(&v.actor, Some(v.chat), key, on).await {
                Ok(()) if RESTART.contains(&key) => {
                    refusal(&v.t(&format!("switch.{key}")), &v.t("restart"), switches_page(v))
                }
                Ok(()) => switches_page(v),
                Err(error) => {
                    let why = crate::ui::render::error(v.tr, &error).text();
                    refusal(&v.t(&format!("switch.{key}")), &why, switches_page(v))
                }
            }
        }
    };
    v.show(press, &rendered).await
}
