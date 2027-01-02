//! A plugin's settings from its `config_schema`: bools flip, others ask a value, secrets are masked. `current`: the
//! value held; `shown`: the same as a page shows it; `title`, `view`: the plugin's settings page; `press`: change or
//! reset.

use rmlx_types::PluginSetting;

use super::install::{WAIT, ask};
use super::{Viewer, after, answer, code, colour, footer, key, keyed, show, why};
use crate::dispatch::handler::{HandlerError, Press};
use crate::ui::render::{ButtonStyle, Rendered};

fn current(s: &PluginSetting) -> String {
    s.value.clone().or_else(|| s.default.clone()).unwrap_or_default()
}

fn shown(v: &Viewer<'_>, s: &PluginSetting) -> Rendered {
    let value = match (current(s), s.kind.as_str()) {
        (value, _) if value.is_empty() => v.t("not_set").into(),
        (value, "bool") => {
            let on = value == "true";
            Rendered::switched(v.t(if on { "enabled" } else { "disabled" }), on)
        }
        (value, _) => code(value),
    };
    if s.value.is_none() && s.default.is_some() { value.about(v.t("default_mark")) } else { value }
}

fn title(v: &Viewer<'_>, name: &str) -> Rendered {
    Rendered::title(v.ta("settings_title", &[("name", name)]))
}

pub(super) async fn view(v: &Viewer<'_>, name: &str) -> Result<Rendered, HandlerError> {
    let settings = v.ctx.core.plugins_settings(&v.actor, Some(v.chat), name).await?;
    let rows = settings.iter().map(|s| (s.key.to_uppercase(), shown(v, s)));
    let r = title(v, name);
    let r = if settings.is_empty() { r.note(v.t("no_settings")) } else { r.fields(rows) };
    let keys = settings.iter().enumerate().map(|(i, s)| {
        let button = key(s.key.to_uppercase(), "cfge", &format!("{name}:{i}"));
        if s.kind == "bool" { button.map(|b| b.toggle(current(s) == "true")) } else { button }
    });
    let mut r = keyed(r, keys);
    if !settings.is_empty() {
        r = keyed(r, [colour(key(v.t("reset_all"), "cfgr", name), ButtonStyle::Danger)]);
    }
    Ok(footer(v, r, "view", name))
}

pub(super) async fn press(v: &Viewer<'_>, press: &Press) -> Result<(), HandlerError> {
    let (args, chat, core) = (press.data.args(), Some(v.chat), &v.ctx.core);
    if press.data.action() == "cfgr" {
        for s in core.plugins_settings(&v.actor, chat, args).await? {
            core.plugins_set_setting(&v.actor, chat, args, &s.key, None).await?;
        }
        answer(v, press, &v.t("cleared"), false).await?;
        return show(v, press, &view(v, args).await?).await;
    }
    let (name, index) = args.rsplit_once(':').unwrap_or((args, ""));
    let settings = core.plugins_settings(&v.actor, chat, name).await?;
    let Some(s) = index.parse::<usize>().ok().and_then(|i| settings.get(i)) else {
        return answer(v, press, &v.t("setting_gone"), true).await;
    };
    if s.kind == "bool" {
        let on = current(s) == "true";
        core.plugins_set_setting(&v.actor, chat, name, &s.key, Some((!on).to_string())).await?;
        answer(v, press, "", false).await?;
        return show(v, press, &view(v, name).await?).await;
    }
    answer(v, press, "", false).await?;
    let mut rows = vec![(v.t("setting"), code(s.key.to_uppercase())), (v.t("current"), shown(v, s))];
    let mut bounds: Vec<String> = [("min", &s.min), ("max", &s.max)]
        .into_iter()
        .filter_map(|(key, n)| Some(v.ta(key, &[("value", n.as_deref()?)])))
        .collect();
    if !s.choices.is_empty() {
        bounds.push(v.ta("one_of", &[("values", &s.choices.join(", "))]));
    }
    if !bounds.is_empty() {
        rows.push((v.t("limits"), bounds.join(", ").into()));
    }
    let r = title(v, name);
    let r = if s.description.is_empty() { r } else { r.note(s.description.as_str()) };
    let how = v.t(if matches!(s.kind.as_str(), "int" | "float") { "send_number" } else { "send_value" });
    let prompt = r.fields(rows).note(how).rows([(
        v.tr.get("tg.input.time_left", &[]),
        v.tr.get("tg.input.seconds", &[("seconds", &WAIT.as_secs().to_string())]),
    )]);
    let Some(message) = ask(v, press, prompt, name).await? else { return Ok(()) };
    v.ctx.transport.delete(message.at).await?;
    let set = core.plugins_set_setting(&v.actor, chat, name, &s.key, Some(message.text.trim().to_owned())).await;
    let settings = view(v, name).await?;
    let rendered = match set {
        Ok(()) => settings,
        Err(error) => after(Rendered::title(s.key.to_uppercase()).note(why(v, &error)).plain("\n\n"), settings),
    };
    show(v, press, &rendered).await
}
