//! `/list`: a menu picks search options, then matches from every drive go on a Telegraph page. `list`, `run`: open the
//! options menu; `press`: toggles, Cancel and search; `search`, `drives`: query the drives; `headed`: a card
//! with the search words; `menu`, `toggles`: draw and read the options; `pages`, `entry_nodes`: build the pages.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime};

use rmlx_engine::core::CoreError;
use rmlx_types::{Actor, Entry, EntryKind, RemoteQuery};
use tracing::warn;

use crate::client::telegraph::{Node, br, link, tag, text};
use crate::client::transport::MessageRef;
use crate::dispatch::callback::{CallbackError, Menu};
use crate::dispatch::handler::{Call, Ctx, Handled, HandlerError, Press};
use crate::settings::text_setting;
use crate::ui::format::size;
use crate::ui::menu::button;
use crate::ui::render::{self, Button, ButtonStyle, Rendered, Tr};

const LIFE: Duration = Duration::from_secs(600);
const PAGE_BYTES: usize = 39_000;

struct Open {
    key: String,
    expires: SystemTime,
}

type Key = (usize, i64, i64);

static OPEN: LazyLock<Mutex<HashMap<Key, Open>>> = LazyLock::new(Mutex::default);

fn open() -> MutexGuard<'static, HashMap<Key, Open>> {
    OPEN.lock().unwrap_or_else(PoisonError::into_inner)
}

fn map_key(ctx: &Ctx, at: MessageRef) -> Key {
    (std::ptr::from_ref(ctx).addr(), at.chat.chat, at.id)
}

fn bare(id: &str) -> &str {
    ["mtp:", "tp:", "sa:"].iter().find_map(|prefix| id.strip_prefix(prefix)).unwrap_or(id)
}

pub fn list(ctx: Arc<Ctx>, call: Call) -> Handled {
    Box::pin(async move { run(&ctx, call).await })
}

async fn run(ctx: &Ctx, call: Call) -> Result<(), HandlerError> {
    let key = call.args.trim();
    if key.is_empty() {
        ctx.reply(&call.message, &super::how(ctx, &call, "tg_drive.list")).await?;
        return Ok(());
    }
    let at = ctx.reply(&call.message, &menu(&call.tr, key, true, false)).await?;
    let expires = ctx.clock.now() + LIFE;
    let mut waiting = open();
    waiting.retain(|_, open| open.expires > ctx.clock.now());
    waiting.insert(map_key(ctx, at), Open { key: key.to_owned(), expires });
    ctx.menus.open(at.chat.chat, at.id, Menu { area: "gdlist", owner: Some(call.actor.user), expires });
    Ok(())
}

pub fn press(ctx: Arc<Ctx>, press: Press) -> Handled {
    Box::pin(async move { pressed(&ctx, press).await })
}

async fn pressed(ctx: &Ctx, press: Press) -> Result<(), HandlerError> {
    let at = press.callback.message;
    let key = match open().get(&map_key(ctx, at)) {
        Some(open) => open.key.clone(),
        None => return Err(CallbackError::Unknown.into()),
    };
    ctx.transport.answer(press.callback.id, &Rendered::new(), false).await?;
    let (recursive, user_token) = toggles(press.data.args());
    match press.data.action() {
        "cancel" => {
            open().remove(&map_key(ctx, at));
            ctx.menus.close(at.chat.chat, at.id);
            ctx.transport.edit(at, &Rendered::title(press.tr.get("tg_drive.list.canceled", &[]))).await?;
        }
        "rec" | "ut" => {
            let (recursive, user_token) =
                if press.data.action() == "rec" { (!recursive, user_token) } else { (recursive, !user_token) };
            ctx.transport.edit(at, &menu(&press.tr, &key, recursive, user_token)).await?;
        }
        action @ ("folders" | "files" | "both") => {
            open().remove(&map_key(ctx, at));
            ctx.menus.close(at.chat.chat, at.id);
            let searching = headed(&press.tr, "searching", &key);
            ctx.transport.edit(at, &searching).await?;
            let kind = match action {
                "folders" => EntryKind::Folders,
                "files" => EntryKind::Files,
                _ => EntryKind::Both,
            };
            search(ctx, &press.tr, &press.actor, at, &key, Choice { kind, recursive, user_token }).await?;
        }
        _ => return Err(CallbackError::Malformed.into()),
    }
    Ok(())
}

struct Choice {
    kind: EntryKind,
    recursive: bool,
    user_token: bool,
}

async fn search(
    ctx: &Ctx,
    tr: &Tr,
    actor: &Actor,
    at: MessageRef,
    key: &str,
    choice: Choice,
) -> Result<(), HandlerError> {
    let mut found: Vec<(String, String, Vec<Entry>)> = Vec::new();
    let (mut searched, mut failed) = (false, None);
    for (name, drive, index) in drives(ctx, tr, actor, choice.user_token).await? {
        let query = RemoteQuery { text: key.to_owned(), kind: choice.kind, recursive: choice.recursive, drive };
        match ctx.core.remote_search(actor, Some(at.chat), query).await {
            Ok(entries) => {
                searched = true;
                if !entries.is_empty() {
                    found.push((name, index, entries));
                }
            }
            Err(error @ CoreError::Refused(_)) => {
                ctx.transport.edit(at, &render::error(tr, &error)).await?;
                return Ok(());
            }
            Err(error) => {
                warn!(%error, "a drive wasn't searched");
                failed = Some(render::error(tr, &error));
            }
        }
    }
    let (nodes, n) = pages(tr, key, &found);
    let rendered = if !searched {
        headed(tr, "failed", key).note(failed.unwrap_or_else(|| tr.get("tg_drive.list.no_drive", &[]).into()))
    } else if n == 0 {
        let help = if choice.recursive { "none_inside_help" } else { "none_help" };
        headed(tr, "none", key).note(tr.get(&format!("tg_drive.list.{help}"), &[]))
    } else {
        headed(tr, "title", key).note(tr.get("tg_drive.list.found", &[("n", &n.to_string())]))
    };
    let telegraph = crate::ui::done::telegraph(ctx).filter(|_| n > 0);
    let rendered = match telegraph {
        Some(telegraph) => match telegraph.publish(&tr.get("tg_drive.list.title", &[]), &nodes).await {
            Ok(path) => {
                let view = Button::url(tr.get("tg_drive.list.view", &[]), format!("https://telegra.ph/{path}"));
                rendered.row([view.styled(ButtonStyle::Primary)])
            }
            Err(error) => {
                warn!(%error, "the page of a Drive search");
                Rendered::title(tr.get("tg_drive.list.no_page", &[])).note(tr.get("tg.refused.other", &[]))
            }
        },
        None => rendered,
    };
    ctx.transport.edit(at, &rendered).await?;
    Ok(())
}

fn headed(tr: &Tr, title: &str, key: &str) -> Rendered {
    Rendered::title(tr.get(&format!("tg_drive.list.{title}"), &[])).plain("\n").code(key)
}

async fn drives(
    ctx: &Ctx,
    tr: &Tr,
    actor: &Actor,
    user_token: bool,
) -> Result<Vec<(String, String, String)>, HandlerError> {
    if user_token {
        let user = ctx.config.user(actor.user).await.map_err(CoreError::from)?;
        let id = text_setting(&user, "GDRIVE_ID").unwrap_or_default();
        let index = text_setting(&user, "INDEX_URL").unwrap_or_default();
        return Ok(vec![(tr.get("tg_drive.list.user_choice", &[]), format!("mtp:{}", bare(&id)), index)]);
    }
    let categories = ctx.core.categories(actor.user).await?;
    let token_pickle = categories.len() > 1;
    Ok(categories
        .into_iter()
        .map(|c| {
            let name = if c.name == "Root" { "Main".to_owned() } else { c.name };
            let id = if token_pickle { format!("tp:{}", c.drive_id) } else { c.drive_id };
            (name, id, c.index)
        })
        .collect())
}

fn menu(tr: &Tr, key: &str, recursive: bool, user_token: bool) -> Rendered {
    let t = |key: &str| tr.get(&format!("tg_drive.list.{key}"), &[]);
    let args = format!("{} {}", word(recursive), word(user_token));
    let button = |key: &str, action: &str| button(t(key), "gdlist", action, &args);
    headed(tr, "title", key)
        .note(t("options"))
        .row([button("folders", "folders"), button("files", "files")].into_iter().flatten())
        .row(button("both", "both").map(|b| b.styled(ButtonStyle::Primary)))
        .row(
            [
                button("recursive", "rec").map(|b| b.toggle(recursive)),
                button("user_token", "ut").map(|b| b.toggle(user_token)),
            ]
            .into_iter()
            .flatten(),
        )
        .row(button("cancel", "cancel").map(|b| b.styled(ButtonStyle::Danger)))
}

fn toggles(args: &str) -> (bool, bool) {
    let mut words = args.split_whitespace();
    (words.next() == Some("True"), words.next().is_some_and(|w| w == "True"))
}

fn word(on: bool) -> &'static str {
    if on { "True" } else { "False" }
}

pub(super) fn pages(tr: &Tr, key: &str, drives: &[(String, String, Vec<Entry>)]) -> (Vec<Vec<Node>>, usize) {
    let mut all: Vec<Vec<Node>> = Vec::new();
    let mut page: Vec<Node> = Vec::new();
    let (mut bytes, mut n) = (0, 0);
    for (no, (name, index, entries)) in drives.iter().enumerate() {
        if no == 0 {
            page.push(tag("h3", vec![text(tr.get("tg_drive.list.heading", &[("key", key)]))]));
        }
        if !name.is_empty() {
            let no = (no + 1).to_string();
            page.push(tag("h4", vec![text(tr.get("tg_drive.list.drive_heading", &[("no", &no), ("name", name)]))]));
        }
        let mut items = Vec::new();
        for entry in entries {
            let nodes = entry_nodes(tr, entry, index);
            bytes += nodes.iter().map(|node| node.to_string().len()).sum::<usize>();
            items.push(tag("li", nodes));
            n += 1;
            if bytes > PAGE_BYTES {
                page.push(tag("ol", std::mem::take(&mut items)));
                all.push(std::mem::take(&mut page));
                bytes = 0;
            }
        }
        if !items.is_empty() {
            page.push(tag("ol", items));
        }
    }
    if !page.is_empty() {
        all.push(page);
    }
    (all, n)
}

fn entry_nodes(tr: &Tr, entry: &Entry, index: &str) -> Vec<Node> {
    let label = |key: &str| tr.get(&format!("tg_drive.list.{key}"), &[]);
    let id = bare(&entry.id);
    let folders = format!("https://drive.google.com/drive/folders/{id}");
    if entry.mime.as_deref() == Some("application/vnd.google-apps.shortcut") && !entry.folder {
        return vec![link(&folders, vec![text(entry.name.clone())]), text(format!("  ·  {}", label("shortcut")))];
    }
    let (about, drive) = if entry.folder {
        (label("folder"), folders)
    } else {
        (entry.size.map(size).unwrap_or_default(), format!("https://drive.google.com/uc?id={id}&export=download"))
    };
    let mut links = vec![(drive, "drive_link")];
    if !index.is_empty() {
        links.push((format!("{index}findpath?id={id}"), "index_link"));
        let kinds = ["image/", "video/", "audio/"];
        if !entry.folder && entry.mime.as_deref().is_some_and(|m| kinds.iter().any(|kind| m.starts_with(kind))) {
            links.push((format!("{index}findpath?id={id}&view=true"), "view_link"));
        }
    }
    let mut nodes = vec![tag("code", vec![text(entry.name.clone())]), br()];
    nodes.extend((!about.is_empty()).then(|| text(about)));
    for (url, key) in links {
        nodes.extend((nodes.len() > 2).then(|| text("  ·  ")));
        nodes.push(link(&url, vec![text(label(key))]));
    }
    nodes
}
