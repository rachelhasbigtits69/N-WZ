//! One `/usetting` key's screen: set, reset, add or remove dict entries, each reading the user's next message.
//! `menu`, `screen`: draw the key; `card`: what it does, its value, how to answer, an example and details; `ask`:
//! prompts and applies the reply; `prompt`: waits with Back and Close; `waiting`: the page with the time left; `set`,
//! `add_one`, `remove_one`: apply text; `dumps`: checks the bot can reach each dump chat.

use rmlx_telegram::markup;
use rmlx_types::py_literal::PyValue;
use rmlx_types::{OptionValue, settings};

use super::parse::{self, Bad, DICTS};
use super::value::{borrowed, dict, text as raw, value};
use super::{Values, View, not_saved};
use crate::commands::settings::session;
use crate::dispatch::handler::{HandlerError, Press};
use crate::ui::input::{self, Input, Wanted};
use crate::ui::menu::grid;
use crate::ui::render::{self, ButtonStyle, Rendered};

pub(super) async fn menu(v: &View<'_>, press: &Press, key: &str) -> Result<(), HandlerError> {
    v.answer(press, "", false).await?;
    v.show(press, &screen(v, &v.values().await?, key)).await
}

pub(super) fn screen(v: &View<'_>, values: &Values, key: &str) -> Rendered {
    let file = Values::file(key).is_some();
    let own = if file { values.stored(key) } else { values.own(key).is_some() };
    let set = match key {
        _ if file => "file",
        "USER_SESSION" => "sesset",
        _ => "set",
    };
    let name = v.t(if own { "change" } else { "set" });
    let how = v.ta("press", &[("button", &name), ("what", &v.t(&format!("ask.{key}")))]);
    let r = card(v, values, key, how, v.maybe(&format!("example.{key}")));
    let mut buttons = vec![v.button(name, set, key).map(|b| b.styled(ButtonStyle::Primary))];
    if own {
        let (text, action) = if file { ("remove", "remove") } else { ("reset", "reset") };
        buttons.push(v.button(v.t(text), action, key).map(|b| b.styled(ButtonStyle::Danger)));
        if key == "THUMBNAIL" {
            buttons.push(v.button(v.t("view_thumb"), "view", ""));
        } else if DICTS.contains(&key) {
            buttons.push(v.button(v.t("add_one_button"), "addone", key));
            buttons.push(v.button(v.t("remove_one_button"), "rmone", key));
        }
    }
    v.foot(grid(r, buttons.into_iter().flatten().collect(), 2), "page", super::page::of(key))
}

fn card(v: &View<'_>, values: &Values, key: &str, how: String, example: Option<String>) -> Rendered {
    let now = value(v, values, key, true);
    let now = if borrowed(values, key) { now.about(v.t("bot_default")) } else { now };
    let r = Rendered::title(v.name(key)).note(v.read(&format!("about.{key}")));
    let r = r.fields([(v.t("now"), now)]).plain("\n\n").plain(how);
    let r = example.into_iter().fold(r, Rendered::example);
    let more = v.maybe(&format!("more.{key}")).map(|more| markup::read::<Rendered>(&more).plain("\n"));
    let more = more.unwrap_or_default().bold(v.t("key")).plain(" ⟩ ").code(key);
    r.plain("\n").blockquote(more, true)
}

pub(super) async fn reset(v: &View<'_>, press: &Press, key: &str) -> Result<(), HandlerError> {
    if key == "USER_SESSION" {
        session::remove(v.ctx, &v.actor, v.chat).await?;
    } else {
        v.ctx.core.set_user_setting(&v.actor, Some(v.chat), key, None).await?;
    }
    v.answer(press, &v.t("reset_done"), true).await?;
    v.show(press, &screen(v, &v.values().await?, key)).await
}

pub(super) async fn ask(v: &View<'_>, press: &Press, key: &str) -> Result<(), HandlerError> {
    v.answer(press, "", false).await?;
    let action = press.data.action();
    let (what, example) = match action {
        "set" => (format!("ask.{key}"), format!("example.{key}")),
        "addone" => ("add_one".to_owned(), format!("example.{key}")),
        _ => ("remove_one".to_owned(), "remove_one_example".to_owned()),
    };
    let Some(message) = prompt(v, press, key, &what, &example, Wanted::Text).await? else { return Ok(()) };
    let text = message.text;
    let done = match action {
        "set" => set(v, key, &text).await,
        "addone" => add_one(v, key, &text).await,
        _ => remove_one(v, key, &text).await,
    };
    if let Err(why) = done {
        v.ctx.transport.send(press.callback.message.chat, None, &not_saved(v, why)).await?;
    }
    v.show(press, &screen(v, &v.values().await?, key)).await
}

pub(super) async fn prompt(
    v: &View<'_>,
    press: &Press,
    key: &str,
    what: &str,
    example: &str,
    wanted: Wanted,
) -> Result<Option<crate::client::transport::Message>, HandlerError> {
    let how = v.ta("send", &[("what", &v.t(what))]);
    let page = v.foot(card(v, &v.values().await?, key, how, v.maybe(example)), "menu", key);
    v.show(press, &waiting(v, &page)).await?;
    match input::wait(v.ctx, press, wanted, &page).await {
        Input::Got(message) => Ok(Some(*message)),
        Input::TimedOut => {
            v.show(press, &screen(v, &v.values().await?, key)).await?;
            Ok(None)
        }
        Input::Ended => Ok(None),
    }
}

pub(super) fn waiting(v: &View<'_>, page: &Rendered) -> Rendered {
    let left = v.tr.get("tg.input.seconds", &[("seconds", "60")]);
    page.clone().rows([(v.tr.get("tg.input.time_left", &[]), left)])
}

fn refused(v: &View<'_>, Bad(key, args): Bad) -> Rendered {
    let args: Vec<(&str, &str)> = args.iter().map(|(k, a)| (*k, a.as_str())).collect();
    Rendered::from(v.ta(&format!("bad.{key}"), &args))
}

async fn store(v: &View<'_>, key: &str, value: OptionValue) -> Result<(), Rendered> {
    v.ctx.core.set_user_setting(&v.actor, Some(v.chat), key, Some(value)).await.map_err(|e| render::error(v.tr, &e))
}

pub(super) async fn set(v: &View<'_>, key: &str, text: &str) -> Result<(), Rendered> {
    let value = if key == "LEECH_DUMP_CHATS" {
        dumps(v, text).await?
    } else {
        let kind = settings().into_iter().find(|s| s.key == key).map(|s| s.kind).unwrap_or(rmlx_types::Kind::Any);
        parse::value(key, text, &kind).map_err(|bad| refused(v, bad))?
    };
    store(v, key, value).await
}

async fn dumps(v: &View<'_>, text: &str) -> Result<OptionValue, Rendered> {
    let pairs = parse::dump_chats(text).map_err(|bad| refused(v, bad))?;
    let mut chats = Vec::new();
    for (name, dest) in pairs {
        let (chat, thread) = parse::dest(&dest);
        let id = match chat.parse::<i64>() {
            Ok(id) => Ok(id),
            Err(_) => v.ctx.transport.resolve_chat(chat.trim_start_matches('@')).await,
        };
        let reached = match id {
            Ok(id) => v.ctx.transport.chat(id).await.map(|_| id),
            Err(e) => Err(e),
        };
        let Ok(id) = reached else { return Err(Rendered::from(v.ta("bad.unreachable", &[("chat", chat)]))) };
        let dest = match thread {
            Some(thread) => PyValue::Str(format!("{id}|{thread}")),
            None => PyValue::Int(id),
        };
        parse::set(&mut chats, PyValue::Str(name), dest);
    }
    if chats.is_empty() {
        return Err(Rendered::from(v.t("bad.nothing")));
    }
    Ok(OptionValue::Str(parse::repr(&PyValue::Dict(chats))))
}

async fn add_one(v: &View<'_>, key: &str, text: &str) -> Result<(), Rendered> {
    let values = v.values().await.map_err(|_| Rendered::from(v.t("bad.not_dict")))?;
    let own = values.own(key);
    let refuse = |bad| refused(v, bad);
    if key == "DRIVE_CAT" {
        let mut cats = parse::cat_lines(&raw(own));
        let new = parse::dict(key, text, "not_dict").and_then(parse::drive_cats).map_err(refuse)?;
        for cat in new {
            match cats.iter_mut().find(|c| c.0 == cat.0) {
                Some(old) => *old = cat,
                None => cats.push(cat),
            }
        }
        return store(v, key, OptionValue::Str(parse::drive_cat_lines(&cats))).await;
    }
    let mut pairs: Vec<(PyValue, PyValue)> = dict(own).into_iter().map(|(k, v)| (PyValue::Str(k), v)).collect();
    let new = match key {
        "LEECH_DUMP_CHATS" => match dumps(v, text).await? {
            OptionValue::Str(new) => {
                dict(Some(&OptionValue::Str(new))).into_iter().map(|(k, v)| (PyValue::Str(k), v)).collect()
            }
            _ => Vec::new(),
        },
        "FFMPEG_CMDS" => parse::dict(key, text, "not_dict").and_then(parse::ffmpeg).map_err(refuse)?,
        _ => parse::dict(key, text, "not_dict").map_err(refuse)?,
    };
    for (k, val) in new {
        parse::set(&mut pairs, k, val);
    }
    store(v, key, OptionValue::Str(parse::repr(&PyValue::Dict(pairs)))).await
}

async fn remove_one(v: &View<'_>, key: &str, text: &str) -> Result<(), Rendered> {
    let names: Vec<&str> = text.split('/').map(str::trim).filter(|n| !n.is_empty()).collect();
    let values = v.values().await.map_err(|_| Rendered::from(v.t("bad.nothing")))?;
    let own = values.own(key);
    let value = if key == "DRIVE_CAT" {
        let cats = parse::cat_lines(&raw(own));
        parse::drive_cat_lines(&cats.into_iter().filter(|(n, _, _)| !names.contains(&n.as_str())).collect::<Vec<_>>())
    } else {
        let pairs = dict(own).into_iter().filter(|(k, _)| !names.contains(&k.as_str()));
        parse::repr(&PyValue::Dict(pairs.map(|(k, v)| (PyValue::Str(k), v)).collect()))
    };
    store(v, key, OptionValue::Str(value)).await
}
