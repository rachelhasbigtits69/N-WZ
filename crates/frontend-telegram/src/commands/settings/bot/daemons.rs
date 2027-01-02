//! The owner's aria2 and qBittorrent option editors: live options overlaid with stored ones, applied by `Core`; names
//! that run programs or reach files are refused and passwords are write-only. `Daemon`: aria2 or qBittorrent, its
//! settings; `options`, `page`: list the live options; `set`, `refused`: save or reject an edit; `press`, `edit`:
//! handle button presses and prompts.

use rmlx_types::options::{aria2, qbit};
use rmlx_types::{OptionValue, Secret};

use super::{PER_PAGE, View, answer, blue, footer, held, jump, key, keyed, pager, refusal, reveal, stored, time_left};
use crate::dispatch::handler::{HandlerError, Press};
use crate::ui::input::{self, Input, Wanted, wait};
use crate::ui::render::Rendered;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Daemon {
    Aria2,
    Qbit,
}

impl Daemon {
    fn of(code: &str) -> Self {
        if code.starts_with('q') { Self::Qbit } else { Self::Aria2 }
    }

    const fn code(self) -> &'static str {
        match self {
            Self::Aria2 => "a",
            Self::Qbit => "q",
        }
    }

    const fn page(self) -> &'static str {
        match self {
            Self::Aria2 => "aria",
            Self::Qbit => "qbit",
        }
    }

    fn title(self, v: &View<'_>) -> String {
        v.ta("options", &[("name", &v.t(self.page()))])
    }

    const fn id(self) -> &'static str {
        match self {
            Self::Aria2 => "aria2",
            Self::Qbit => "qbittorrent",
        }
    }

    const fn setting(self) -> &'static str {
        match self {
            Self::Aria2 => "ARIA2C_OPTIONS",
            Self::Qbit => "QBIT_OPTIONS",
        }
    }

    fn check(self, name: &str) -> Result<(), String> {
        match self {
            Self::Aria2 => aria2::check(name),
            Self::Qbit => qbit::check(name),
        }
    }
}

async fn options(v: &View<'_>, daemon: Daemon) -> Result<Vec<(String, String)>, HandlerError> {
    let mut all = v.ctx.core.daemon_options(&v.actor, Some(v.chat), daemon.id()).await?;
    for (key, value) in stored(v, daemon.setting()) {
        match all.iter_mut().find(|(k, _)| *k == key) {
            Some(slot) => slot.1 = value,
            None => all.push((key, value)),
        }
    }
    let per_download = ["checksum", "index-out", "out", "pause", "select-file"];
    all.retain(|(k, _)| daemon == Daemon::Qbit || !per_download.contains(&k.as_str()));
    for (key, value) in &mut all {
        if (key.contains("passw") || key.contains("secret")) && !value.is_empty() {
            *value = Secret::new(std::mem::take(value)).masked();
        }
    }
    Ok(all)
}

async fn page(v: &View<'_>, daemon: Daemon, start: &str, editing: bool) -> Result<Rendered, HandlerError> {
    let all = options(v, daemon).await?;
    let state = if editing { "e" } else { "v" };
    let data = |to: &str| format!("{to}:{state}");
    if start == "all" {
        return Ok(jump(v, &daemon.title(v), all.iter().map(|(name, _)| name.as_str()), daemon.page(), data));
    }
    let start = start.parse().unwrap_or(0);
    let hint = v.t(if editing { "options_edit" } else { "options_view" });
    let shown = all.iter().skip(start).take(PER_PAGE);
    let shown = shown.map(|(name, _)| key(name.replace('_', " "), "opt", &format!("{}{state}:{name}", daemon.code())));
    let r = keyed(Rendered::title(daemon.title(v)).note(hint), shown);
    let other = if editing {
        key(v.t("view_state"), daemon.page(), &format!("{start}:v"))
    } else {
        blue(key(v.t("edit_state"), daemon.page(), &format!("{start}:e")))
    };
    let more = (daemon == Daemon::Aria2).then(|| key(v.t("add_key"), "opt", "ae:"));
    let keys = std::iter::once(other).chain(more);
    Ok(footer(v, keyed(pager(r, start, all.len(), daemon.page(), "all", data), keys), "root", ""))
}

async fn refused(v: &View<'_>, daemon: Daemon, what: &str, why: String) -> Result<Rendered, HandlerError> {
    Ok(refusal(what, &why, page(v, daemon, "0", true).await?))
}

async fn set(v: &View<'_>, daemon: Daemon, key: &str, value: &str) -> Result<Rendered, HandlerError> {
    if let Err(name) = daemon.check(key) {
        return refused(v, daemon, key, v.ta("refused_option", &[("name", &name)])).await;
    }
    let mut pairs = stored(v, daemon.setting());
    match pairs.iter_mut().find(|(k, _)| k == key) {
        Some(slot) => value.clone_into(&mut slot.1),
        None => pairs.push((key.to_owned(), value.to_owned())),
    }
    let list = pairs.into_iter().map(|(k, v)| OptionValue::Str(format!("{k}={v}"))).collect();
    match v.ctx.core.set_bot_setting(&v.actor, Some(v.chat), daemon.setting(), Some(OptionValue::List(list))).await {
        Ok(()) => page(v, daemon, "0", true).await,
        Err(error) => refused(v, daemon, key, crate::ui::render::error(v.tr, &error).text()).await,
    }
}

pub(super) async fn press(v: &View<'_>, press: &Press) -> Result<(), HandlerError> {
    let (action, args) = (press.data.action(), press.data.args());
    match action {
        "aria" | "qbit" => {
            answer(v, press, "", false).await?;
            let (start, state) = args.split_once(':').unwrap_or((args, "v"));
            let daemon = Daemon::of(action);
            v.show(press, &page(v, daemon, start, state == "e").await?).await
        }
        "empty" => {
            answer(v, press, "", false).await?;
            let (code, key) = args.split_once(':').unwrap_or_default();
            v.show(press, &set(v, Daemon::of(code), key, "").await?).await
        }
        _ => {
            let (code, key) = args.split_once(':').unwrap_or_default();
            let daemon = Daemon::of(code);
            if code.ends_with('v') {
                let value = options(v, daemon).await?.into_iter().find(|(k, _)| k == key).map(|(_, v)| v);
                return reveal(v, press, key, value.unwrap_or_default()).await;
            }
            edit(v, press, daemon, key).await
        }
    }
}

async fn edit(v: &View<'_>, press: &Press, daemon: Daemon, name: &str) -> Result<(), HandlerError> {
    if input::refused(v.ctx, press).await? {
        return Ok(());
    }
    answer(v, press, "", false).await?;
    let prompt = if name.is_empty() {
        Rendered::title(v.t("add_key")).note(v.t("new_key")).example("https-proxy-user:value")
    } else {
        let now = options(v, daemon).await?.into_iter().find(|(k, _)| k == name).map(|(_, v)| v).unwrap_or_default();
        let r = Rendered::title(name).fields([(v.t("now"), held(v, &now))]).note(v.t("send_value"));
        keyed(r, [key(v.t("empty"), "empty", &format!("{}:{name}", daemon.code()))])
    };
    let prompt = footer(v, prompt, daemon.page(), "0:e");
    v.show(press, &time_left(v, prompt.clone())).await?;
    let rendered = match wait(v.ctx, press, Wanted::Text, &prompt).await {
        Input::Ended => return Ok(()),
        Input::TimedOut => page(v, daemon, "0", true).await?,
        Input::Got(message) => {
            let typed = message.text.trim();
            let (name, value) = if name.is_empty() {
                let (k, v) = typed.split_once(':').unwrap_or((typed, ""));
                (k.trim(), v.trim())
            } else {
                (name, typed)
            };
            let value = match value.to_lowercase().as_str() {
                "true" | "false" => value.to_lowercase(),
                _ => value.to_owned(),
            };
            set(v, daemon, name, &value).await?
        }
    };
    v.show(press, &rendered).await
}
