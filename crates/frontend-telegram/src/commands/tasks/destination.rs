//! Turns `-ud`, `-up` and `-gc` names into destinations before submit, opening a picker for unknown names. `resolve`:
//! the whole step; `dump`, `gdrive_category`: name lookups; `cloud_defaults`: the user's or bot's `gd`/`rc` targets;
//! `category`, `flag`: reread flags; `cloud`, `upload_path`, `dict`, `text`: small readers.

pub mod picker;

use rmlx_engine::args::{self, CLONE_FLAGS, FLAGS, Value};
use rmlx_engine::core::CoreError;
use rmlx_types::py_literal::{self, PyValue};
use rmlx_types::{ChatRef, Destination, OptionValue, Settings, TgTarget};

use self::picker::{Kind, remote};
use crate::dispatch::handler::{Call, Ctx, HandlerError};
use crate::ui::render::Rendered;

pub async fn resolve(ctx: &Ctx, call: &Call, dest: Destination) -> Result<Option<Destination>, HandlerError> {
    let user = ctx.config.user(call.actor.user).await.map_err(CoreError::from)?;
    match dest {
        Destination::Telegram { chat, copy, pm } => {
            let chat = match chat {
                Some(TgTarget::Named(name)) => match dump(ctx, call, &user, &name).await? {
                    Some(chat) => Some(chat),
                    None => return Ok(None),
                },
                chat => chat,
            };
            let copy = match copy {
                Some(TgTarget::Pm) => {
                    Some(pm.map_or(TgTarget::Pm, |pm| TgTarget::Chat(ChatRef { chat: pm, thread: None })))
                }
                Some(TgTarget::Named(name)) => Some(TgTarget::parse(&upload_path(&user, &name).unwrap_or(name))),
                copy => copy,
            };
            Ok(Some(Destination::Telegram { chat, copy, pm }))
        }
        Destination::Hosts(_) | Destination::YouTube => Ok(Some(dest)),
        dest => {
            let dest = match category(call) {
                Some(category) => match gdrive_category(ctx, call, &category).await? {
                    Some(dest) => dest,
                    None => return Ok(None),
                },
                None => match dest {
                    Destination::Named(name) => {
                        upload_path(&user, &name).and_then(|v| cloud(&v)).unwrap_or(Destination::Named(name))
                    }
                    Destination::GDrive { id: None, index: None } if flag(call, "-up").is_none() => {
                        ctx.core.default_upload(call.actor.user).await?
                    }
                    dest => dest,
                },
            };
            let dest = match dest {
                Destination::Named(name) if name == "gdl" => {
                    match remote::pick(ctx, call, remote::Source::Drive, true).await? {
                        Some(id) => Destination::GDrive { id: Some(id), index: None },
                        None => return Ok(None),
                    }
                }
                Destination::Named(name) if name == "rcl" => {
                    match remote::pick(ctx, call, remote::Source::Rclone, true).await? {
                        Some(path) => Destination::Rclone { path: Some(path) },
                        None => return Ok(None),
                    }
                }
                dest => dest,
            };
            Ok(Some(cloud_defaults(&user, dest)))
        }
    }
}

pub(super) async fn dump(
    ctx: &Ctx,
    call: &Call,
    user: &dyn Settings,
    name: &str,
) -> Result<Option<TgTarget>, HandlerError> {
    let mut dumps = dict(&*ctx.config, "LEECH_DUMP_CHATS");
    for (key, value) in dict(user, "LEECH_DUMP_CHATS") {
        match dumps.iter_mut().find(|(k, _)| *k == key) {
            Some(old) => old.1 = value,
            None => dumps.push((key, value)),
        }
    }
    if let Some((_, value)) = dumps.iter().find(|(k, _)| k == name) {
        return Ok(Some(TgTarget::parse(value)));
    }
    if dumps.is_empty() {
        let text = call.tr.get("ul_dump.unknown", &[("name", name)]);
        ctx.reply(&call.message, &Rendered::from(text)).await?;
        return Ok(None);
    }
    let names = dumps.iter().map(|(k, _)| k.clone()).collect();
    let picked = picker::ask(ctx, call, Kind::Dump, names, Some(name), "ul_dump.cancelled").await?;
    Ok(picked.and_then(|at| dumps.get(at)).map(|(_, value)| TgTarget::parse(value)))
}

async fn gdrive_category(ctx: &Ctx, call: &Call, category: &str) -> Result<Option<Destination>, HandlerError> {
    let all = match ctx.core.category_dest(call.actor.user, category).await? {
        Ok(dest) => return Ok(Some(dest)),
        Err(all) => all,
    };
    let names = all.iter().map(|(n, _)| n.clone()).collect();
    let picked = picker::ask(ctx, call, Kind::Category, names, None, "ul_dump.cancelled").await?;
    Ok(picked.and_then(|at| all.into_iter().nth(at)).map(|(_, dest)| dest))
}

fn cloud_defaults(user: &dyn Settings, dest: Destination) -> Destination {
    let tokens = matches!(user.get("USER_TOKENS"), Some(OptionValue::Bool(true)));
    let set = |value: String| (!value.is_empty()).then_some(value);
    match dest {
        Destination::GDrive { id, index } => {
            let id = id.or_else(|| set(text(user, "GDRIVE_ID"))).map(|id| {
                let tagged = ["mtp:", "tp:", "sa:"].iter().any(|p| id.starts_with(p));
                if tokens && !tagged { format!("mtp:{id}") } else { id }
            });
            Destination::GDrive { id, index }
        }
        Destination::Rclone { path } => {
            let path = path.or_else(|| set(text(user, "RCLONE_PATH"))).map(|path| {
                let path = if tokens && !path.starts_with("mrcc:") { format!("mrcc:{path}") } else { path };
                path.trim_matches('/').to_owned()
            });
            Destination::Rclone { path }
        }
        dest => dest,
    }
}

fn category(call: &Call) -> Option<String> {
    match flag(call, "-gc") {
        Some(Value::Text(category)) if !category.is_empty() => Some(category),
        _ => None,
    }
}

fn flag(call: &Call, name: &str) -> Option<Value> {
    let message = &call.message;
    let text = if message.text.is_empty() { message.caption.as_deref().unwrap_or_default() } else { &message.text };
    let line = text.split('\n').next().unwrap_or_default();
    let rest = line.split_once(' ').map_or("", |(_, rest)| rest);
    let table = if matches!(call.name, "clone" | "cl") { CLONE_FLAGS } else { FLAGS };
    args::parse_with(rest, table).flags.remove(name)
}

fn cloud(value: &str) -> Option<Destination> {
    let dest = args::parse(&format!("-up {value}")).task(false).ok()?.dest;
    (!matches!(dest, Destination::Named(_))).then_some(dest)
}

fn upload_path(user: &dyn Settings, name: &str) -> Option<String> {
    dict(user, "UPLOAD_PATHS").into_iter().find(|(k, _)| k == name).map(|(_, v)| v)
}

pub(super) fn dict(settings: &dyn Settings, key: &str) -> Vec<(String, String)> {
    let Some(OptionValue::Str(text)) = settings.get(key) else { return Vec::new() };
    let Ok(PyValue::Dict(pairs)) = py_literal::parse(&text) else { return Vec::new() };
    pairs
        .into_iter()
        .filter_map(|(k, v)| {
            let value = match v {
                PyValue::Int(n) => n.to_string(),
                PyValue::Str(s) => s,
                _ => return None,
            };
            Some((k.as_str()?.to_owned(), value))
        })
        .collect()
}

pub(super) fn text(settings: &dyn Settings, key: &str) -> String {
    match settings.get(key) {
        Some(OptionValue::Str(value)) => value.trim().to_owned(),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests;
