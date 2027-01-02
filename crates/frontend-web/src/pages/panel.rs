//! The dashboard's pages and `/panel`: the Telegram commands' features in the browser, through the same core doors.
//! `admin_page`: sends a normal user to the downloads instead; `Proven`: session plus CSRF, required for changes; `me`,
//! `stats`, `log`, `audit`, `update`: reads, including the version check; `restart`, `install`: restart and self-update;
//! `failed`: shows only a refusal's arguments, as other errors can hold keys.

use std::sync::LazyLock;

use axum::extract::{FromRequestParts, State};
use axum::http::request::Parts;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use rmlx_engine::access::secret;
use rmlx_engine::config::i18n::I18n;
use rmlx_engine::config::settings::ConfigError;
use rmlx_engine::core::{CoreError, FrontendOp};
use rmlx_types::{Actor, Check, Origin, Role, Secret};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::login::no_store;
use crate::auth::{Viewer, csrf, session};
use crate::state::Web;

mod cloud;
mod feeds;
mod people;
mod plugins;
mod settings;
#[cfg(test)]
mod tests;

static I18N: LazyLock<I18n> = LazyLock::new(|| I18n::embedded().unwrap_or_default());

pub(super) type Answer = Result<Response, Response>;

pub fn routes() -> Router<Web> {
    let pages = Router::new()
        .route("/search", get(page))
        .route("/cloud", get(page))
        .route("/feeds", get(page))
        .route("/settings", get(page))
        .route("/bot", get(admin_page))
        .route("/users", get(admin_page))
        .route("/plugins", get(admin_page))
        .route("/system", get(page));
    pages
        .route("/panel/me", get(me))
        .route("/panel/stats", get(stats))
        .route("/panel/log", get(log))
        .route("/panel/audit", get(audit))
        .route("/panel/restart", post(restart))
        .route("/panel/update", get(update).post(install))
        .merge(settings::routes())
        .merge(people::routes())
        .merge(feeds::routes())
        .merge(cloud::routes())
        .merge(plugins::routes())
}

pub(super) struct Proven {
    pub actor: Actor,
    pub origin: Origin,
}

impl FromRequestParts<Web> for Proven {
    type Rejection = StatusCode;

    async fn from_request_parts(parts: &mut Parts, web: &Web) -> Result<Self, StatusCode> {
        let viewer = Viewer::from_request_parts(parts, web).await?;
        csrf::check(&viewer, csrf::given(&parts.headers, None))?;
        if !csrf::same_origin(&parts.headers) {
            return Err(StatusCode::FORBIDDEN);
        }
        let cookie = session::cookie(&parts.headers).ok_or(StatusCode::UNAUTHORIZED)?;
        Ok(Self { actor: viewer.actor, origin: Origin::Web { session: Secret::new(secret::hash(cookie)) } })
    }
}

pub(crate) fn say(key: &str, args: &[(&str, &str)]) -> String {
    I18N.text("en", key, args).unwrap_or_else(|_| key.to_owned())
}

pub(super) fn said(status: StatusCode, text: &str) -> Response {
    no_store((status, Json(json!({ "error": text }))).into_response())
}

pub(super) fn sent(value: impl Serialize) -> Response {
    no_store(Json(value).into_response())
}

pub(super) fn done() -> Response {
    StatusCode::NO_CONTENT.into_response()
}

pub(super) fn failed(error: CoreError) -> Response {
    tracing::warn!(%error, "a browser's request was refused");
    let status = match &error {
        CoreError::Auth(_) => StatusCode::FORBIDDEN,
        CoreError::NoTask => StatusCode::NOT_FOUND,
        _ => StatusCode::BAD_REQUEST,
    };
    let text = match &error {
        CoreError::Refused(refusal) => {
            let args: Vec<_> = refusal.args.iter().map(|(name, value)| (*name, value.as_str())).collect();
            say(refusal.key, &args)
        }
        CoreError::Config(ConfigError::Invalid(why)) => format!("That value doesn't fit: {why}."),
        CoreError::PluginChoose(names) => format!("It holds several plugins. Pick one of: {}.", names.join(", ")),
        CoreError::NoPlugins => "This build has no plugins.".to_owned(),
        error => match error.key() {
            "ul_rclone.no_destination" | "ul_gdrive.no_destination" => {
                "No cloud is set up. Choose This PC instead.".to_owned()
            }
            "auth.owner_only" => "Only the owner can do that.".to_owned(),
            "ul_tg.no_chat" => "Set LEECH_LOG_CHAT, or send /start to the bot in Telegram first.".to_owned(),
            "registry.none_accepts" => "Nothing here can do that. A tool or an account may be missing.".to_owned(),
            key => say(key, &[]),
        },
    };
    said(status, &text)
}

pub(super) fn see(viewer: Result<Viewer, StatusCode>, headers: &HeaderMap, mut values: Value) -> Response {
    match viewer {
        Ok(viewer) => {
            values["csrf"] = json!(viewer.csrf);
            super::values(headers, &values)
        }
        Err(StatusCode::UNAUTHORIZED) => {
            no_store((StatusCode::SEE_OTHER, [(header::LOCATION, "/login")]).into_response())
        }
        Err(status) => status.into_response(),
    }
}

async fn page(headers: HeaderMap, viewer: Result<Viewer, StatusCode>) -> Response {
    see(viewer, &headers, json!({}))
}

async fn admin_page(State(web): State<Web>, headers: HeaderMap, viewer: Result<Viewer, StatusCode>) -> Response {
    if let Ok(viewer) = &viewer
        && !web.core.has_role(&viewer.actor, None, Role::Sudo).await
    {
        return no_store((StatusCode::SEE_OTHER, [(header::LOCATION, "/tasks")]).into_response());
    }
    page(headers, viewer).await
}

pub(super) async fn role(web: &Web, actor: &Actor) -> Result<Role, Response> {
    web.core.allow(actor, None, FrontendOp::Help).await.map_err(failed)
}

async fn me(State(web): State<Web>, viewer: Viewer) -> Answer {
    let role = role(&web, &viewer.actor).await?;
    Ok(sent(json!({
        "role": role,
        "telegram": web.host.telegram.then_some(&*web.name),
        "version": rmlx_engine::VERSION,
        "port": crate::http::port(&web),
        "url": web.core.base_url(),
        "ai": crate::ai::offered(&web, &viewer.actor).await,
    })))
}

async fn stats(State(web): State<Web>, viewer: Viewer) -> Answer {
    web.core.allow(&viewer.actor, None, FrontendOp::Stats).await.map_err(failed)?;
    let Some(sampler) = &web.host.sampler else { return Ok(sent(json!({}))) };
    let s = sampler.latest();
    let mut body = json!({
        "uptime": s.uptime.as_secs(),
        "rss": s.rss,
        "ram": [s.ram_used, s.ram_total],
        "disk": [s.disk_total.saturating_sub(s.disk_free), s.disk_total],
    });
    if web.core.has_role(&viewer.actor, None, Role::Sudo).await {
        let top: Vec<_> = s.top.iter().map(|p| json!({ "name": p.name, "cpu": p.cpu, "mem": p.mem })).collect();
        body["system"] = json!({
            "cpu": s.cpu,
            "cores": s.cpus.logical,
            "swap": [s.swap_used, s.swap_total],
            "net": [s.net_received, s.net_sent],
            "uptime": s.system_uptime.as_secs(),
            "top": top,
            "missing": sampler.missing(),
        });
    }
    Ok(sent(body))
}

fn tail(log: &[u8], most: usize) -> &[u8] {
    if log.len() <= most {
        return log;
    }
    let end = &log[log.len() - most..];
    end.iter().position(|&b| b == b'\n').map_or(end, |at| &end[at + 1..])
}

async fn log(State(web): State<Web>, viewer: Viewer) -> Answer {
    web.core.allow(&viewer.actor, None, FrontendOp::Log).await.map_err(failed)?;
    let log = match tokio::fs::read(web.host.data.join("logs").join("rmlx.log")).await {
        Ok(log) => log,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(_) => return Err(said(StatusCode::INTERNAL_SERVER_ERROR, "The log can't be read.")),
    };
    let text = String::from_utf8_lossy(tail(&log, 256 * 1024)).into_owned();
    Ok(no_store(([(header::CONTENT_TYPE, "text/plain; charset=utf-8")], text).into_response()))
}

async fn audit(State(web): State<Web>, viewer: Viewer) -> Answer {
    let entries = web.core.audit_log(&viewer.actor, None, 100).await.map_err(failed)?;
    Ok(sent(entries))
}

async fn restart(State(web): State<Web>, caller: Proven) -> Answer {
    web.core.allow(&caller.actor, None, FrontendOp::Restart).await.map_err(failed)?;
    web.host.restart.cancel();
    Ok(done())
}

async fn update(State(web): State<Web>, viewer: Viewer) -> Answer {
    Ok(sent(match web.core.update_check(&viewer.actor, None).await.map_err(failed)? {
        Check::UpToDate => json!({ "text": "RMLX is up to date." }),
        Check::Available(version) => json!({ "text": format!("Version {version} is out."), "version": version }),
        Check::Off(key) => json!({ "text": say(key, &[]) }),
    }))
}

#[derive(Deserialize)]
struct Install {
    version: String,
}

async fn install(State(web): State<Web>, caller: Proven, Json(body): Json<Install>) -> Answer {
    web.core.update_install(&caller.actor, None, &body.version).await.map_err(failed)?;
    web.host.restart.cancel();
    Ok(done())
}

fn download(name: &str, bytes: Vec<u8>) -> Response {
    let mut headers = HeaderMap::new();
    headers.insert(header::CONTENT_TYPE, header::HeaderValue::from_static("application/octet-stream"));
    if let Ok(value) = format!("attachment; filename=\"{name}\"").parse() {
        headers.insert(header::CONTENT_DISPOSITION, value);
    }
    no_store((headers, bytes).into_response())
}
