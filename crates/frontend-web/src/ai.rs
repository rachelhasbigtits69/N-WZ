//! The browser's AI box, for session cookies only, never tokens. `routes`: the `/ai` pages; `guard`: AI off is 404 to
//! everyone, then session, then CSRF on POST; `turn`, `poll`: start and long-poll a turn; `confirm`: answers the
//! caller's own card; `plain`: strips markup to text.

pub(crate) mod turns;

#[cfg(test)]
mod tests;

use std::time::Duration;

use axum::Json;
use axum::Router;
use axum::extract::{Path, Query, State};
use axum::http::header;
use axum::http::{HeaderMap, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use rmlx_engine::access::secret;
use rmlx_types::{Actor, Answer, Ask, OptionValue, Origin, PromptId, Secret};
use serde::Deserialize;
use serde_json::{Value, json};
use turns::Status;

use crate::api::ApiError;
use crate::auth::{Viewer, csrf, session};
use crate::error;
use crate::state::Web;

const POLL: Duration = Duration::from_secs(25);
const MAX: usize = 4000;

pub fn routes() -> Router<Web> {
    Router::new()
        .route("/ai", get(page))
        .route("/ai/turn", post(turn))
        .route("/ai/turn/{id}", get(poll))
        .route("/ai/confirm/{id}", post(confirm))
}

fn provided(web: &Web) -> bool {
    web.assistant.is_some()
        && matches!(web.core.setting("AI_PROVIDER"), Some(OptionValue::Str(provider)) if !provider.is_empty())
}

pub(crate) async fn offered(web: &Web, actor: &Actor) -> bool {
    provided(web) && matches!(web.core.user_setting(actor, None, "AI_ENABLED").await, Ok(Some(OptionValue::Bool(true))))
}

async fn guard(
    web: &Web,
    uri: &Uri,
    headers: &HeaderMap,
    viewer: Result<Viewer, StatusCode>,
    post: bool,
    page: bool,
) -> Result<Viewer, Response> {
    if !provided(web) {
        return Err(error::not_found(uri.clone()).await);
    }
    let viewer = match viewer {
        Ok(viewer) if viewer.csrf.is_some() => viewer,
        Ok(_) | Err(StatusCode::UNAUTHORIZED) => {
            return Err(if page {
                (StatusCode::SEE_OTHER, [(header::LOCATION, "/login"), (header::CACHE_CONTROL, "no-store")])
                    .into_response()
            } else {
                StatusCode::UNAUTHORIZED.into_response()
            });
        }
        Err(status) => return Err(status.into_response()),
    };
    if post && (csrf::check(&viewer, csrf::given(headers, None)).is_err() || !csrf::same_origin(headers)) {
        return Err(StatusCode::FORBIDDEN.into_response());
    }
    if offered(web, &viewer.actor).await { Ok(viewer) } else { Err(error::not_found(uri.clone()).await) }
}

fn plain(markup: &str) -> String {
    let mut stripped = String::with_capacity(markup.len());
    let mut rest = markup;
    while let Some(open) = rest.find('<') {
        stripped.push_str(&rest[..open]);
        rest = match rest[open + 1..].find('>') {
            Some(close) => &rest[open + close + 2..],
            None => "",
        };
    }
    stripped.push_str(rest);
    stripped.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&amp;", "&")
}

async fn page(State(web): State<Web>, uri: Uri, headers: HeaderMap, viewer: Result<Viewer, StatusCode>) -> Response {
    let viewer = match guard(&web, &uri, &headers, viewer, false, true).await {
        Ok(viewer) => viewer,
        Err(response) => return response,
    };
    crate::pages::values(
        &headers,
        &json!({
            "csrf": viewer.csrf.as_deref().unwrap_or(""),
            "name": &*web.name,
        }),
    )
}

#[derive(Deserialize)]
struct TurnBody {
    text: Option<String>,
    quoted: Option<String>,
}

async fn turn(
    State(web): State<Web>,
    uri: Uri,
    headers: HeaderMap,
    viewer: Result<Viewer, StatusCode>,
    Json(body): Json<TurnBody>,
) -> Response {
    let viewer = match guard(&web, &uri, &headers, viewer, true, false).await {
        Ok(viewer) => viewer,
        Err(response) => return response,
    };
    let Some(text) = body.text else { return StatusCode::BAD_REQUEST.into_response() };
    if text.trim().is_empty() || text.chars().count() > MAX {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let lang = match web.core.user_setting(&viewer.actor, None, "DEFAULT_LANG").await {
        Ok(Some(OptionValue::Str(lang))) if !lang.is_empty() => lang,
        _ => "en".to_owned(),
    };
    let Some(cookie) = session::cookie(&headers) else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    let origin = Origin::Web { session: Secret::new(secret::hash(cookie)) };
    let ask = Ask { text, quoted: body.quoted, lang };
    match web.turns.start(&web, &viewer.actor, origin, ask) {
        Some(id) => (StatusCode::CREATED, Json(json!({ "id": id }))).into_response(),
        None => StatusCode::CONFLICT.into_response(),
    }
}

#[derive(Deserialize)]
struct Seen {
    seen: Option<u64>,
}

fn status_json(status: &Status) -> Value {
    match status {
        Status::Running => json!({ "status": "running" }),
        Status::Confirm { id, text, diff } => json!({ "status": "confirm", "id": id, "text": text, "diff": diff }),
        Status::Done(text) => json!({ "status": "done", "text": text }),
    }
}

async fn poll(
    State(web): State<Web>,
    uri: Uri,
    headers: HeaderMap,
    Path(id): Path<u64>,
    Query(seen): Query<Seen>,
    viewer: Result<Viewer, StatusCode>,
) -> Response {
    let viewer = match guard(&web, &uri, &headers, viewer, false, false).await {
        Ok(viewer) => viewer,
        Err(response) => return response,
    };
    let Some(mut rx) = web.turns.watch(viewer.actor.user, id) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let status = tokio::time::timeout(POLL, async {
        loop {
            let status = rx.borrow_and_update().clone();
            let wait = match &status {
                Status::Running => true,
                Status::Confirm { id, .. } => seen.seen == Some(*id),
                Status::Done(_) => false,
            };
            if !wait {
                return status;
            }
            if rx.changed().await.is_err() {
                return Status::Done(String::new());
            }
        }
    })
    .await
    .unwrap_or(Status::Running);
    Json(status_json(&status)).into_response()
}

#[derive(Deserialize)]
struct Choice {
    confirmed: Option<bool>,
}

async fn confirm(
    State(web): State<Web>,
    uri: Uri,
    headers: HeaderMap,
    Path(id): Path<u64>,
    viewer: Result<Viewer, StatusCode>,
    Json(choice): Json<Choice>,
) -> Response {
    let viewer = match guard(&web, &uri, &headers, viewer, true, false).await {
        Ok(viewer) => viewer,
        Err(response) => return response,
    };
    let Some(confirmed) = choice.confirmed else { return StatusCode::BAD_REQUEST.into_response() };
    match web.core.answer(&viewer.actor, None, PromptId(id), Answer::Confirmed(confirmed)).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => ApiError::from(error).into_response(),
    }
}
