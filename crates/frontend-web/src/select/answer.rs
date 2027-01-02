//! Handles the selector's data requests. `handle`: dispatches by mode; `caller`: link secret or `initData`, never a
//! cookie; `get`: the file tree; `selection`: answers the prompt; `rename`: renames where the engine can; `failed`:
//! maps core refusals to statuses. The core does the owner check.

use std::net::IpAddr;

use axum::body::Bytes;
use axum::http::{HeaderMap, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use rmlx_engine::core::CoreError;
use rmlx_engine::runtime::prompts::AnswerError;
use rmlx_types::{Actor, Answer, Prompt, PromptId, Rename};
use serde::Deserialize;
use serde_json::json;

use super::{Args, PATH, tree};
use crate::auth::init_data;
use crate::error;
use crate::state::Web;

const NO_RENAME: &str = "Cannot rename aria2c torrent file";
const SUBMITTED: &str = "Your selection has been submitted successfully.";
const RENAMED: &str = "Rename successfully.";

#[derive(Deserialize)]
struct RenameBody {
    #[serde(rename = "type")]
    kind: String,
    old_path: String,
    new_path: String,
}

pub(super) async fn handle(
    web: &Web,
    method: &Method,
    headers: &HeaderMap,
    from: Option<IpAddr>,
    args: &Args,
    body: &Bytes,
) -> Response {
    let prompt = match args.prompt.as_deref().map(str::parse::<u64>) {
        Some(Ok(id)) => PromptId(id),
        Some(Err(_)) => return bad("Invalid prompt."),
        None => return bad("Prompt not specified."),
    };
    let actor = match caller(web, headers, from, prompt, args.key.as_deref()).await {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    match (method, args.mode.as_deref()) {
        (&Method::GET, Some("get")) => get(web, &actor, prompt).await,
        (&Method::POST, Some("selection")) => selection(web, &actor, prompt, body).await,
        (&Method::POST, Some("rename")) => rename(web, &actor, prompt, body).await,
        _ => bad("Mode is not specified."),
    }
}

async fn caller(
    web: &Web,
    headers: &HeaderMap,
    from: Option<IpAddr>,
    prompt: PromptId,
    key: Option<&str>,
) -> Result<Actor, Response> {
    if let Some(key) = key {
        let linked = shaped(key).then(|| web.core.prompt_by_link(key)).flatten().filter(|(id, _)| *id == prompt);
        return linked.map_or_else(|| Err(forbidden()), |(_, actor)| Ok(actor));
    }
    let Some(value) = headers.get(init_data::HEADER) else { return Err(unauthorized()) };
    match init_data::viewer(value, web, from).await {
        Ok(viewer) => Ok(viewer.actor),
        Err(StatusCode::UNAUTHORIZED) => Err(unauthorized()),
        Err(_) => Err(error::internal(PATH)),
    }
}

async fn get(web: &Web, actor: &Actor, id: PromptId) -> Response {
    let pending = match web.core.prompt(actor, None, id).await {
        Ok(pending) => pending,
        Err(err) => return failed(err),
    };
    let files = match pending.prompt {
        Prompt::SelectFiles(files) => files,
        _ => return error::respond(PATH, StatusCode::NOT_FOUND, "ended"),
    };
    let engine = if pending.renames { "qbittorrent" } else { "other" };
    ok(json!({ "files": tree::tree(&files), "engine": engine }))
}

async fn selection(web: &Web, actor: &Actor, id: PromptId, body: &Bytes) -> Response {
    let ids = match serde_json::from_slice::<serde_json::Value>(body) {
        Ok(value) => tree::selected_ids(&value),
        Err(_) => None,
    };
    let Some(ids) = ids else { return bad("Invalid request.") };
    if ids.is_empty() {
        return bad("No files selected.");
    }
    if let Err(err) = web.core.answer(actor, None, id, Answer::Selected(ids)).await {
        return failed(err);
    }
    ok(json!({ "files": [], "engine": "", "error": "", "message": SUBMITTED }))
}

async fn rename(web: &Web, actor: &Actor, id: PromptId, body: &Bytes) -> Response {
    let Ok(ask) = serde_json::from_slice::<RenameBody>(body) else { return bad("Invalid request.") };
    let renames = match web.core.prompt(actor, None, id).await {
        Ok(pending) => pending.renames,
        Err(err) => return failed(err),
    };
    if !renames {
        return bad(NO_RENAME);
    }
    let rename = Rename { folder: ask.kind == "folder", old: ask.old_path, new: ask.new_path };
    if let Err(err) = web.core.rename_files(actor, None, id, &[rename]).await {
        return failed(err);
    }
    ok(json!({ "files": [], "engine": "", "error": "", "message": RENAMED }))
}

fn failed(err: CoreError) -> Response {
    match err {
        CoreError::Answer(AnswerError::Ended) | CoreError::NoTask => ended(),
        CoreError::Answer(AnswerError::Invalid) => bad("Invalid selection."),
        CoreError::Refused(refusal) if refusal.key == "prompt.bad_rename" => bad("Invalid rename path."),
        CoreError::Auth(_) | CoreError::Refused(_) => forbidden(),
        other => {
            tracing::warn!(error = %other, "the file selector's core call failed");
            error::internal(PATH)
        }
    }
}

fn shaped(key: &str) -> bool {
    (1..=64).contains(&key.len()) && key.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
}

fn ok(value: serde_json::Value) -> Response {
    (StatusCode::OK, [(header::CONTENT_TYPE, "application/json")], value.to_string()).into_response()
}

fn bad(detail: &str) -> Response {
    error::respond(PATH, StatusCode::BAD_REQUEST, detail)
}

fn forbidden() -> Response {
    error::respond(PATH, StatusCode::FORBIDDEN, "Forbidden")
}

fn unauthorized() -> Response {
    error::respond(PATH, StatusCode::UNAUTHORIZED, "Unauthorized")
}

fn ended() -> Response {
    error::respond(PATH, StatusCode::GONE, "This selection has ended.")
}
