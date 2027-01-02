//! The panel's user and bot settings. `user`, `bot`: every setting by kind; `set_user`, `set_bot`: write or reset;
//! `free`: refuses a port that can't be opened; stored-file upload and removal; `reset`, `export`, `import`: the
//! caller's own settings, the file under a passphrase. A body without `value` never resets.

use std::net::{Ipv4Addr, SocketAddr};

use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path, State};
use axum::http::StatusCode;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use rmlx_engine::core::settings::files::BOT_FILES;
use rmlx_types::pages::{LIMITS, NO_RESET, ON_OFF, RESTART, USER_FILES, USER_PAGES};
use rmlx_types::{Actor, Kind, OptionValue, SettingSpec, settings};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{Answer, Proven, done, download, failed, role, said, say, sent};
use crate::auth::Viewer;
use crate::state::Web;

const WEB: &[&str] = &["PORT", "BASE_URL", "STREAM_BASE_URL", "WEB_ACCESS_PASSWORD", "CORS_ORIGINS", "TRUSTED_PROXIES"];
const TELEGRAM: &[&str] = &[
    "STREAM_TOKENS",
    "CMD_SUFFIX",
    "OWNER_ID",
    "USER_SESSION_STRING",
    "TELEGRAM_HASH",
    "TELEGRAM_API",
    "BOT_TOKEN",
    "TG_PROXY",
    "HELPER_TOKENS",
    "HELPER_STRINGS",
    "HELPER_BOT_PROXIES",
    "HELPER_USER_PROXIES",
    "AUTHORIZED_CHATS",
    "DATABASE_URL",
];
const FILE_MAX: usize = 10 * 1024 * 1024;

pub fn routes() -> Router<Web> {
    Router::new()
        .route("/panel/settings/user", get(user))
        .route("/panel/settings/user/{key}", put(set_user))
        .route("/panel/settings/bot", get(bot))
        .route("/panel/settings/bot/{key}", put(set_bot))
        .route("/panel/files/user/{name}", put(put_user_file).delete(drop_user_file))
        .route("/panel/files/bot/{name}", put(put_bot_file).delete(drop_bot_file))
        .route("/panel/reset", post(reset))
        .route("/panel/export", post(export))
        .route("/panel/import", post(import))
        .layer(DefaultBodyLimit::max(FILE_MAX))
}

fn field(spec: &SettingSpec, value: Option<&OptionValue>, may_edit: bool) -> Value {
    let (kind, choices, min, max) = match &spec.kind {
        Kind::Bool => ("bool", None, None, None),
        Kind::Int { min, max } => ("int", None, min.map(|n| json!(n)), max.map(|n| json!(n))),
        Kind::Float { min, max } => ("float", None, min.map(|n| json!(n)), max.map(|n| json!(n))),
        Kind::Str { choices } => ("text", (!choices.is_empty()).then_some(choices), None, None),
        Kind::List(of) if matches!(**of, Kind::Int { .. }) => ("ints", None, None, None),
        Kind::List(_) | Kind::Pairs => ("lines", None, None, None),
        Kind::Python(_) | Kind::Any => ("code", None, None, None),
    };
    json!({
        "key": spec.key,
        "kind": kind,
        "choices": choices,
        "min": min,
        "max": max,
        "value": value,
        "secret": spec.secret,
        "edit": may_edit,
        "reset": !NO_RESET.contains(&spec.key.as_str()),
        "restart": RESTART.contains(&spec.key.as_str()),
        "help": say(&spec.description, &[]),
    })
}

async fn user(State(web): State<Web>, viewer: Viewer) -> Answer {
    let values = web.core.user_settings(&viewer.actor, None).await.map_err(failed)?;
    let specs = settings();
    let mut groups = Vec::new();
    for page in USER_PAGES {
        let mut fields = Vec::new();
        for &key in page.keys {
            if let Some(&(_, file)) = USER_FILES.iter().find(|(name, _)| *name == key) {
                let stored = web.core.user_file(&viewer.actor, None, file).await.map_err(failed)?.is_some();
                fields.push(json!({ "key": key, "kind": "file", "value": stored, "edit": true }));
            } else if let Some((spec, value)) =
                specs.iter().find(|s| s.key == key).zip(values.iter().find(|v| v.key == key))
            {
                let mut shown = field(spec, value.value.as_ref(), key != "USER_SESSION");
                shown["own"] = json!(value.own);
                shown["reset"] = json!(value.own);
                shown["secret"] = json!(spec.secret || value.hidden);
                fields.push(shown);
            }
        }
        if !fields.is_empty() {
            groups.push(json!({ "name": page.id, "fields": fields }));
        }
    }
    Ok(sent(groups))
}

async fn bot(State(web): State<Web>, viewer: Viewer) -> Answer {
    let values = web.core.bot_settings(&viewer.actor, None).await.map_err(failed)?;
    let role = role(&web, &viewer.actor).await?;
    let mut groups =
        [("web", vec![]), ("switches", vec![]), ("limits", vec![]), ("telegram", vec![]), ("all other", vec![])];
    let mut specs = settings();
    specs.sort_by(|a, b| a.key.cmp(&b.key));
    for spec in specs.iter().filter(|s| s.key != "USER_SESSION") {
        let key = spec.key.as_str();
        let value = values.iter().find(|(k, _)| k == key).map(|(_, v)| v);
        let at = if WEB.contains(&key) {
            0
        } else if ON_OFF.contains(&key) {
            1
        } else if LIMITS.iter().any(|(limit, _)| *limit == key) {
            2
        } else if TELEGRAM.contains(&key) {
            3
        } else {
            4
        };
        let mut shown = field(spec, value, spec.editor().is_some_and(|editor| role >= editor));
        shown["own"] = json!(value.is_some() && value != spec.default.as_ref());
        groups[at].1.push(shown);
    }
    let files: Vec<_> =
        BOT_FILES.iter().map(|(name, needs)| json!({ "key": name, "kind": "file", "edit": role >= *needs })).collect();
    let mut groups: Vec<_> =
        groups.into_iter().map(|(name, fields)| json!({ "name": name, "fields": fields })).collect();
    groups.push(json!({ "name": "files", "fields": files }));
    Ok(sent(groups))
}

#[derive(Deserialize)]
struct Set {
    #[serde(deserialize_with = "Option::deserialize")]
    value: Option<OptionValue>,
}

async fn set_user(State(web): State<Web>, caller: Proven, Path(key): Path<String>, Json(body): Json<Set>) -> Answer {
    web.core.set_user_setting(&caller.actor, None, &key, body.value).await.map_err(failed)?;
    Ok(done())
}

async fn set_bot(State(web): State<Web>, caller: Proven, Path(key): Path<String>, Json(body): Json<Set>) -> Answer {
    if key == "PORT" {
        web.core.allow_ops(&caller.actor, None, &["set_bot_setting"]).await.map_err(failed)?;
        free(&web, body.value.as_ref()).await?;
    }
    web.core.set_bot_setting(&caller.actor, None, &key, body.value).await.map_err(failed)?;
    Ok(done())
}

async fn free(web: &Web, value: Option<&OptionValue>) -> Result<(), axum::response::Response> {
    let Some(OptionValue::Int(port)) = value else { return Ok(()) };
    let Ok(port @ 1..) = u16::try_from(*port) else {
        return Err(said(StatusCode::BAD_REQUEST, "A port is a number from 1 to 65535."));
    };
    if crate::http::port(web) == Some(port) {
        return Ok(());
    }
    match tokio::net::TcpListener::bind(SocketAddr::from((Ipv4Addr::UNSPECIFIED, port))).await {
        Ok(_) => Ok(()),
        Err(_) => Err(said(StatusCode::BAD_REQUEST, "That port is in use or not allowed here. Try another.")),
    }
}

async fn user_file(web: &Web, actor: &Actor, name: &str, bytes: Option<&[u8]>) -> Answer {
    let Some(&(_, file)) = USER_FILES.iter().find(|(key, _)| *key == name) else {
        return Err(said(StatusCode::NOT_FOUND, "No such file."));
    };
    web.core.put_user_file(actor, None, file, bytes).await.map_err(failed)?;
    Ok(done())
}

async fn put_user_file(State(web): State<Web>, caller: Proven, Path(name): Path<String>, bytes: Bytes) -> Answer {
    user_file(&web, &caller.actor, &name, Some(&bytes)).await
}

async fn drop_user_file(State(web): State<Web>, caller: Proven, Path(name): Path<String>) -> Answer {
    user_file(&web, &caller.actor, &name, None).await
}

async fn put_bot_file(State(web): State<Web>, caller: Proven, Path(name): Path<String>, bytes: Bytes) -> Answer {
    web.core.put_bot_file(&caller.actor, None, &name, Some(&bytes)).await.map_err(failed)?;
    Ok(done())
}

async fn drop_bot_file(State(web): State<Web>, caller: Proven, Path(name): Path<String>) -> Answer {
    web.core.put_bot_file(&caller.actor, None, &name, None).await.map_err(failed)?;
    Ok(done())
}

async fn reset(State(web): State<Web>, caller: Proven) -> Answer {
    web.core.reset_user(&caller.actor, None, caller.actor.user).await.map_err(failed)?;
    Ok(done())
}

#[derive(Deserialize)]
struct Pass {
    passphrase: String,
}

async fn export(State(web): State<Web>, caller: Proven, Json(body): Json<Pass>) -> Answer {
    let (file, _) = web.core.export_settings(&caller.actor, None, &body.passphrase).await.map_err(failed)?;
    Ok(download("rmlx-settings.json", file))
}

#[derive(Deserialize)]
struct Import {
    passphrase: String,
    file: String,
}

async fn import(State(web): State<Web>, caller: Proven, Json(body): Json<Import>) -> Answer {
    let (taken, ignored) =
        web.core.import_settings(&caller.actor, None, body.file.as_bytes(), &body.passphrase).await.map_err(failed)?;
    Ok(sent(json!({ "restored": taken, "left_out": ignored })))
}
