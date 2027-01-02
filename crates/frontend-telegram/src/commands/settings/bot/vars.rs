//! The settings screens of `/bsetting`: paged keys and one key's view, edit and reset, as the caller's role allows.
//! `list`: draws the paged keys; `page`: draws one key's screen; `how`: what to send for its kind; `press`: handles
//! button presses; `set`: stores a value or says why not; `edit`: reads the new value from the user; `parse`: turns
//! typed text into a value by kind, refusing misfits; a proxy list keeps its first empty lines, one per helper.

use rmlx_types::pages::{LIMITS, NO_RESET, RESTART};
use rmlx_types::{Kind, OptionValue, SettingSpec, settings};

use super::{LONG, PER_PAGE, View, answer, blue, footer, held, jump, key, keyed, pager, red, refusal, reveal, shown};
use crate::dispatch::handler::{HandlerError, Press};
use crate::ui::input::{self, Input, Wanted, wait};
use crate::ui::render::Rendered;

const ELSEWHERE: &[&str] = &["ARIA2C_OPTIONS", "QBIT_OPTIONS", "USER_SESSION"];

fn listed() -> Vec<SettingSpec> {
    let mut all: Vec<_> = settings()
        .into_iter()
        .filter(|s| !s.key.starts_with("DISABLE_") && !is_limit(&s.key) && !ELSEWHERE.contains(&s.key.as_str()))
        .collect();
    all.sort_by(|a, b| a.key.cmp(&b.key));
    all
}

fn is_limit(key: &str) -> bool {
    LIMITS.iter().any(|(k, _)| *k == key)
}

pub(super) fn spec(key: &str) -> Option<SettingSpec> {
    settings().into_iter().find(|s| s.key == key && !ELSEWHERE.contains(&key))
}

fn list(v: &View<'_>, start: usize) -> Rendered {
    let keys = listed();
    let shown = keys.iter().skip(start).take(PER_PAGE);
    let r = keyed(Rendered::title(v.t("vars")), shown.map(|s| key(s.key.replace('_', " "), "key", &s.key)));
    footer(v, pager(r, start, keys.len(), "var", "all", str::to_owned), "root", "")
}

fn back(key: &str) -> (&'static str, String) {
    if is_limit(key) {
        return ("lim", super::modules::page_of(key).to_string());
    }
    let at = listed().iter().position(|s| s.key == key).unwrap_or(0);
    ("var", (at / PER_PAGE * PER_PAGE).to_string())
}

fn how(v: &View<'_>, kind: &Kind) -> String {
    match kind {
        Kind::Int { .. } | Kind::Float { .. } => v.t("send_number"),
        Kind::Str { choices } if !choices.is_empty() => v.ta("send_choice", &[("choices", &choices.join(", "))]),
        Kind::List(_) => v.t("send_list"),
        Kind::Pairs => v.t("send_pairs"),
        _ => v.t("send_value"),
    }
}

async fn page(v: &View<'_>, spec: &SettingSpec, editing: bool) -> Result<Rendered, HandlerError> {
    let name = spec.key.as_str();
    let value = v.ctx.core.bot_setting(&v.actor, Some(v.chat), name).await?;
    let on = match value {
        Some(OptionValue::Bool(on)) => Some(on),
        _ => None,
    };
    let text = shown(v, value.as_ref());
    let now = on.map_or_else(|| held(v, &text), |on| Rendered::switched(text.as_str(), on));
    let mut r = Rendered::title(name).note(v.tr.get(&spec.description, &[])).fields([(v.t("now"), now)]);
    let mut keys = Vec::new();
    if text.chars().count() > LONG {
        keys.push(key(v.t("view"), "show", name));
    }
    match spec.editor() {
        Some(role) if v.role >= role => {
            if RESTART.contains(&name) {
                r = r.note(v.t("restart"));
            }
            if spec.kind == Kind::Bool {
                keys.push(key(v.t("on"), "bool", &format!("{name}:on")).map(|b| b.chosen(on == Some(true))));
                keys.push(key(v.t("off"), "bool", &format!("{name}:off")).map(|b| b.chosen(on == Some(false))));
            } else {
                if editing {
                    r = r.note(how(v, &spec.kind));
                } else {
                    keys.push(blue(key(v.t("edit"), "edit", name)));
                }
                if !NO_RESET.contains(&name) {
                    keys.push(red(key(v.t("reset"), "reset", name)));
                }
            }
        }
        Some(_) => r = r.note(v.t("owner_only")),
        None => r = r.note(v.t("locked")),
    }
    let (to, args) = if editing { ("key", name.to_owned()) } else { back(name) };
    Ok(footer(v, keyed(r, keys), to, &args))
}

async fn refused(v: &View<'_>, spec: &SettingSpec, why: String) -> Result<Rendered, HandlerError> {
    Ok(refusal(&spec.key, &why, page(v, spec, false).await?))
}

async fn set(v: &View<'_>, spec: &SettingSpec, value: Option<OptionValue>) -> Result<Rendered, HandlerError> {
    match v.ctx.core.set_bot_setting(&v.actor, Some(v.chat), &spec.key, value).await {
        Ok(()) => page(v, spec, false).await,
        Err(error) => refused(v, spec, crate::ui::render::error(v.tr, &error).text()).await,
    }
}

pub(super) async fn press(v: &View<'_>, press: &Press) -> Result<(), HandlerError> {
    let (action, args) = (press.data.action(), press.data.args());
    if action == "var" {
        answer(v, press, "", false).await?;
        let shown = match args {
            "all" => jump(v, &v.t("vars"), listed().iter().map(|s| s.key.as_str()), "var", str::to_owned),
            _ => list(v, args.parse().unwrap_or(0)),
        };
        return v.show(press, &shown).await;
    }
    let (key, flag) = args.split_once(':').unwrap_or((args, ""));
    let Some(spec) = spec(key) else { return answer(v, press, &v.t("gone"), true).await };
    match action {
        "show" => {
            let value = v.ctx.core.bot_setting(&v.actor, Some(v.chat), key).await?;
            return reveal(v, press, key, shown(v, value.as_ref())).await;
        }
        "edit" => return edit(v, press, &spec).await,
        _ => answer(v, press, "", false).await?,
    }
    let rendered = match action {
        "bool" => set(v, &spec, Some(OptionValue::Bool(flag == "on"))).await?,
        "reset" => set(v, &spec, None).await?,
        _ => page(v, &spec, false).await?,
    };
    v.show(press, &rendered).await
}

async fn edit(v: &View<'_>, press: &Press, spec: &SettingSpec) -> Result<(), HandlerError> {
    if input::refused(v.ctx, press).await? {
        return Ok(());
    }
    answer(v, press, "", false).await?;
    let prompt = page(v, spec, true).await?;
    v.show(press, &super::time_left(v, prompt.clone())).await?;
    let rendered = match wait(v.ctx, press, Wanted::Text, &prompt).await {
        Input::Ended => return Ok(()),
        Input::TimedOut => page(v, spec, false).await?,
        Input::Got(message) => match parse(&spec.kind, &message.text) {
            Some(OptionValue::Str(_)) if spec.key.ends_with("_PROXIES") => {
                set(v, spec, Some(OptionValue::Str(message.text.trim_end().to_owned()))).await?
            }
            Some(value) => set(v, spec, Some(value)).await?,
            None => refused(v, spec, v.tr.get("core.invalid_value", &[])).await?,
        },
    };
    v.show(press, &rendered).await
}

fn parse(kind: &Kind, typed: &str) -> Option<OptionValue> {
    let typed = typed.trim();
    Some(match kind {
        Kind::Bool => OptionValue::Bool(typed.to_lowercase().parse().ok()?),
        Kind::Int { .. } => OptionValue::Int(typed.parse().ok()?),
        Kind::Float { .. } => OptionValue::Float(typed.parse().ok()?),
        Kind::Str { .. } | Kind::Python(_) | Kind::Any => OptionValue::Str(typed.into()),
        Kind::Pairs => OptionValue::List(typed.split_whitespace().map(|p| OptionValue::Str(p.into())).collect()),
        Kind::List(inner) => {
            let typed = typed.strip_prefix('[').and_then(|t| t.strip_suffix(']')).unwrap_or(typed);
            let items: Vec<&str> =
                if typed.contains(',') { typed.split(',').collect() } else { typed.split_whitespace().collect() };
            let items = items.into_iter().map(|i| i.trim().trim_matches(['\'', '"'])).filter(|i| !i.is_empty());
            OptionValue::List(items.map(|i| parse(inner, i)).collect::<Option<_>>()?)
        }
    })
}
