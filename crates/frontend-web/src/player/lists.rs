//! The playlist and merge APIs. `playlist`, `merge`: their JSON routes; `merge_meta`: stream metadata for a merge
//! token; `json_body`: a response with its ETag.

use axum::extract::{Path, Request, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use rmlx_types::StreamError;
use serde::Serialize;
use serde_json::{Value, json};

use super::playlist;
use crate::error;
use crate::state::Web;
use crate::stream::serve::{failed, secured};
use crate::stream::token_ok;

pub(super) async fn playlist(State(web): State<Web>, Path(token): Path<String>, request: Request) -> Response {
    let path = request.uri().path().to_owned();
    if !token_ok(&token) {
        return secured(error::respond(&path, StatusCode::NOT_FOUND, "unknown link"));
    }
    match playlist::listing(&web, &web.player, &token).await {
        Ok(Some(listing)) => secured(json_body(&listing, &format!("\"list-{token}-{}\"", listing.items.len()))),
        Ok(None) => secured(error::respond(&path, StatusCode::NOT_FOUND, "unknown link")),
        Err(err) => secured(failed(&err)),
    }
}

pub(super) async fn merge(State(web): State<Web>, Path(token): Path<String>, request: Request) -> Response {
    let path = request.uri().path().to_owned();
    if !token_ok(&token) {
        return secured(error::respond(&path, StatusCode::NOT_FOUND, "unknown link"));
    }
    match playlist::merge(&web, &web.player, &token).await {
        Ok(Some(merged)) => secured(json_body(&merged, &format!("\"merge-{token}-{}\"", merged.count))),
        Ok(None) => secured(error::respond(&path, StatusCode::NOT_FOUND, "unknown link")),
        Err(err) => secured(failed(&err)),
    }
}

pub(crate) async fn merge_meta(web: &Web, token: &str) -> Result<Option<Value>, StreamError> {
    let Some(merged) = playlist::merge(web, &web.player, token).await? else { return Ok(None) };
    Ok(Some(json!({
        "name": merged.name,
        "size": merged.size,
        "mime": merged.mime,
        "unique_id": "",
        "playable": true,
        "duration": merged.duration,
        "merge": merged,
    })))
}

fn json_body(body: &impl Serialize, etag: &str) -> Response {
    let mut response = (
        [(header::CONTENT_TYPE, "application/json"), (header::CACHE_CONTROL, "private, max-age=300")],
        serde_json::to_string(body).unwrap_or_default(),
    )
        .into_response();
    if let Ok(etag) = HeaderValue::from_str(etag) {
        response.headers_mut().insert(header::ETAG, etag);
    }
    response
}
