//! Plugin install from archive, GitHub, link or marketplace, with the pick among several, the next-message wait and
//! the owner's approval card. `card`, `asks`, `installed`, `tell_owner`: show the approval card; `pick`, `finish`:
//! choose and report; `ask`, `stop`: the wait with Cancel and timeout; `press`: handles the install buttons;
//! `fetched`: the upload under a size limit, or a link.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use rmlx_engine::core::CoreError;
use rmlx_types::{Actor, ApprovalCard, ChatRef, InstallFrom, OptionValue, PermissionAsk, Settings, Surface};
use tracing::warn;

use super::{AREA, Viewer, after, answer, code, colour, dead, footer, key, keyed, marked, rejected, show, why};
use crate::client::transport::Message;
use crate::dispatch::callback::Menu;
use crate::dispatch::handler::{HandlerError, Press};
use crate::ui::format::size;
use crate::ui::menu::MENU_LIFE;
use crate::ui::render::{ButtonStyle, Rendered, untold};

const MAX: u64 = 16 << 20;
pub(super) const WAIT: Duration = Duration::from_secs(120);

struct Pending {
    from: InstallFrom,
    label: String,
    names: Vec<String>,
}

static PENDING: LazyLock<Mutex<HashMap<i64, Pending>>> = LazyLock::new(Mutex::default);

fn pending() -> MutexGuard<'static, HashMap<i64, Pending>> {
    PENDING.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(super) fn forget(telegram: i64) {
    pending().remove(&telegram);
}

pub(super) fn view(v: &Viewer<'_>) -> Rendered {
    let rows = [
        (v.t("needs"), code("plugin.toml")),
        (v.t("accepts"), ".zip, .tar.gz".into()),
        (v.t("limit"), v.ta("limit_value", &[("mb", &(MAX >> 20).to_string())]).into()),
    ];
    let r = Rendered::title(v.t("install_title")).note(v.t("install_hint")).fields(rows).note(v.t("trust"));
    let keys = [("upload_button", "upload"), ("github_button", "github"), ("url_button", "url")];
    footer(v, keyed(r, keys.map(|(text, action)| key(v.t(text), action, ""))), "main", "")
}

pub(super) fn asks(v: &Viewer<'_>, card: &ApprovalCard) -> Vec<(String, Rendered)> {
    if card.asks.is_empty() {
        return vec![(v.t("can"), v.t("no_permissions").into())];
    }
    let row = |ask: &PermissionAsk| {
        let words = Rendered::from(ask.words.as_str()).about(code(ask.permission.as_str()));
        (v.t("can"), if ask.granted { words.about(v.t("granted")) } else { words })
    };
    card.asks.iter().map(row).collect()
}

pub(super) fn card(v: &Viewer<'_>, card: &ApprovalCard) -> Rendered {
    let about = if card.description.is_empty() { v.t("no_description") } else { card.description.clone() };
    let mut rows = asks(v, card);
    if !card.author.is_empty() {
        rows.push((v.t("author"), card.author.clone().into()));
    }
    let r = Rendered::title(card.name.as_str()).about(code(card.version.as_str())).note(about).fields(rows);
    let r = r.note(v.t(if v.owner { "owner_note" } else { "sudo_note" }));
    let approve = v.owner.then(|| colour(key(v.t("approve"), "approve", &card.name), ButtonStyle::Success));
    footer(v, keyed(r, approve), "view", &card.name)
}

pub(super) fn installed(v: &Viewer<'_>, card: &ApprovalCard) -> Rendered {
    Rendered::title(v.t("installed_head"))
        .about(card.name.as_str())
        .plain(" ")
        .code(card.version.as_str())
        .plain("\n\n")
}

async fn tell_owner(v: &Viewer<'_>, installed: &ApprovalCard) {
    let Some(OptionValue::Int(owner)) = v.ctx.config.get("OWNER_ID") else { return };
    if v.owner {
        return;
    }
    let user = match v.ctx.core.identify(owner).await {
        Ok(user) => user,
        Err(error) => return warn!(%error, "the owner, for an approval card"),
    };
    let tr = v.ctx.tr(user).await;
    let chat = ChatRef { chat: owner, thread: None };
    let actor = Actor { user, surface: Surface::Telegram };
    let o = Viewer { ctx: v.ctx, tr: &tr, actor, chat, telegram: owner, owner: true };
    match v.ctx.transport.send(chat, None, &card(&o, installed)).await {
        Ok(at) => {
            let menu = Menu { area: AREA, owner: Some(user), expires: v.ctx.clock.now() + MENU_LIFE };
            v.ctx.menus.open(owner, at.id, menu);
        }
        Err(error) => warn!(%error, "approval card to the owner"),
    }
}

async fn pick(v: &Viewer<'_>) -> Result<Rendered, HandlerError> {
    let Some((label, names)) = pending().get(&v.telegram).map(|p| (p.label.clone(), p.names.clone())) else {
        return Ok(dead(v, "expired", "install", ""));
    };
    let installed = v.list().await?;
    let mut keys = Vec::new();
    let mut rows = vec![(v.t("source"), code(label))];
    for (i, name) in names.iter().enumerate() {
        let there = installed.iter().find(|p| &p.name == name);
        let state =
            there.map_or_else(|| v.t("not_installed"), |p| v.ta("installed_version", &[("version", &p.version)]));
        rows.push((name.clone(), state.into()));
        keys.push(match there {
            Some(_) => marked(name, true, "dup", name),
            None => key(name.clone(), "pick", &i.to_string()),
        });
    }
    let r = Rendered::title(v.t("found_title")).note(v.t("pick_install")).fields(rows);
    Ok(footer(v, keyed(r, keys), "install", ""))
}

async fn finish(
    v: &Viewer<'_>,
    press: &Press,
    from: InstallFrom,
    label: String,
    done: Result<ApprovalCard, CoreError>,
    back: &str,
) -> Result<(), HandlerError> {
    let rendered = match done {
        Ok(installed) => {
            forget(v.telegram);
            tell_owner(v, &installed).await;
            after(self::installed(v, &installed), card(v, &installed))
        }
        Err(CoreError::PluginChoose(names)) => {
            pending().insert(v.telegram, Pending { from, label, names });
            pick(v).await?
        }
        Err(error) => rejected(v, &why(v, &error), super::view(v, back, "0").await?),
    };
    show(v, press, &rendered).await
}

async fn back(v: &Viewer<'_>, plugin: &str) -> Result<Rendered, HandlerError> {
    if plugin.is_empty() { Ok(view(v)) } else { super::settings::view(v, plugin).await }
}

pub(super) async fn ask(
    v: &Viewer<'_>,
    press: &Press,
    prompt: Rendered,
    plugin: &str,
) -> Result<Option<Message>, HandlerError> {
    let cancel = colour(key(v.t("cancel"), "stop", plugin), ButtonStyle::Danger);
    show(v, press, &keyed(prompt, [cancel])).await?;
    let started = tokio::time::Instant::now();
    if let Some(message) = v.ctx.waiters.next(v.chat.chat, v.telegram, WAIT).await {
        return Ok(Some(message));
    }
    if started.elapsed() >= WAIT {
        show(v, press, &back(v, plugin).await?).await?;
    }
    Ok(None)
}

pub(super) async fn stop(v: &Viewer<'_>, press: &Press) -> Result<(), HandlerError> {
    v.ctx.waiters.cancel(v.chat.chat, v.telegram);
    forget(v.telegram);
    answer(v, press, &v.t("cancelled"), false).await?;
    show(v, press, &back(v, press.data.args()).await?).await
}

pub(super) async fn press(v: &Viewer<'_>, press: &Press) -> Result<(), HandlerError> {
    let arg = press.data.args();
    let install = |from: InstallFrom, pick| v.ctx.core.plugins_install(&v.actor, Some(v.chat), from, pick);
    match press.data.action() {
        "dup" => answer(v, press, &v.t("already_added"), true).await,
        "pick" => {
            let chosen = pending().get(&v.telegram).and_then(|p| {
                let name = p.names.get(arg.parse::<usize>().ok()?)?;
                Some((p.from.clone(), p.label.clone(), name.clone()))
            });
            let Some((from, label, name)) = chosen else { return answer(v, press, &v.t("expired"), true).await };
            if v.list().await?.iter().any(|p| p.name == name) {
                return answer(v, press, &v.t("already_added"), true).await;
            }
            answer(v, press, &v.ta("installing", &[("name", &name)]), false).await?;
            let done = install(from.clone(), Some(name)).await;
            finish(v, press, from, label, done, "install").await
        }
        "get" => {
            answer(v, press, &v.t("fetching"), false).await?;
            show(v, press, &v.ta("downloading", &[("name", arg)]).into()).await?;
            let from = InstallFrom::Market(arg.to_owned());
            let done = install(from.clone(), None).await;
            finish(v, press, from, arg.to_owned(), done, "mkt").await
        }
        action => {
            answer(v, press, "", false).await?;
            let titled = |title: &str, hint: &str| Rendered::title(v.t(title)).note(v.t(hint));
            let prompt = match action {
                "upload" => titled("upload_title", "send_archive").fields([(v.t("needs"), code("plugin.toml"))]),
                "github" => titled("github_title", "send_repo").example(v.t("repo_example")),
                _ => titled("url_title", "send_link"),
            };
            let Some(message) = ask(v, press, prompt, "").await? else { return Ok(()) };
            let Some((from, label)) = fetched(v, press, action, &message).await? else { return Ok(()) };
            let done = install(from.clone(), None).await;
            finish(v, press, from, label, done, "install").await
        }
    }
}

async fn fetched(
    v: &Viewer<'_>,
    press: &Press,
    action: &str,
    message: &Message,
) -> Result<Option<(InstallFrom, String)>, HandlerError> {
    if action != "upload" {
        v.ctx.transport.delete(message.at).await?;
        let spec = message.text.trim().to_owned();
        show(v, press, &v.ta("fetching_spec", &[("spec", &spec)]).into()).await?;
        let from = if action == "github" { InstallFrom::Github(spec.clone()) } else { InstallFrom::Url(spec.clone()) };
        return Ok(Some((from, spec)));
    }
    let Some(document) = &message.document else {
        v.ctx.transport.delete(message.at).await?;
        show(v, press, &rejected(v, &v.t("not_a_file"), view(v))).await?;
        return Ok(None);
    };
    let downloaded = if document.size > MAX {
        Err(v.ta("too_big", &[("size", &size(document.size)), ("limit", &size(MAX))]))
    } else {
        show(v, press, &v.t("downloading_archive").into()).await?;
        v.ctx.transport.download(message.at, MAX).await.map_err(|e| untold(v.tr, &e))
    };
    v.ctx.transport.delete(message.at).await?;
    match downloaded {
        Ok(bytes) => Ok(Some((InstallFrom::Upload(bytes), document.name.clone().unwrap_or_else(|| "upload".into())))),
        Err(why) => {
            show(v, press, &rejected(v, &why, view(v))).await?;
            Ok(None)
        }
    }
}
