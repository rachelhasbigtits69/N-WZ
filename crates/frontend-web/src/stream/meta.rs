//! `/api/stream/<t>`: a stream's metadata. `meta`: the route, falling back to `merge` for merge tokens; `playlist`,
//! `neighbour`: the adjacent playlist entries, skipping unreadable ones.

use axum::extract::{Path, Request, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use rmlx_engine::core::streams::Neighbours;
use rmlx_types::Streamer;
use serde_json::{Value, json};

use super::serve::{failed, no_client, secured};
use super::token_ok;
use crate::error;
use crate::state::Web;

pub(super) async fn meta(State(web): State<Web>, Path(token): Path<String>, request: Request) -> Response {
    let (parts, _) = request.into_parts();
    let path = parts.uri.path().to_owned();
    if !token_ok(&token) {
        return secured(error::respond(&path, StatusCode::NOT_FOUND, "unknown link"));
    }
    let stream = match web.core.stream_resolve(&token).await {
        Ok(Some(stream)) => stream,
        Ok(None) => return merge(&web, &token, &path).await,
        Err(err) => {
            tracing::error!(%err, "stream meta lookup failed");
            return secured(error::internal(&path));
        }
    };
    let Some(streamer) = web.streamer.as_deref() else {
        return secured(no_client());
    };
    let media = match streamer.media(stream.message).await {
        Ok(media) => media,
        Err(err) => return secured(failed(&err)),
    };
    let mut meta = json!({
        "name": media.name,
        "size": media.size,
        "mime": media.mime,
        "unique_id": media.unique_id,
        "playable": media.mime.starts_with("video/") || media.mime.starts_with("audio/"),
    });
    if let Ok(Some(nav)) = web.core.neighbours(&token).await {
        meta["playlist"] = playlist(&web, streamer, &nav).await;
    }
    secured(
        ([(header::CONTENT_TYPE, "application/json"), (header::CACHE_CONTROL, "no-store")], meta.to_string())
            .into_response(),
    )
}

async fn merge(web: &Web, token: &str, path: &str) -> Response {
    match crate::player::merge_meta(web, token).await {
        Ok(Some(meta)) => secured(
            ([(header::CONTENT_TYPE, "application/json"), (header::CACHE_CONTROL, "no-store")], meta.to_string())
                .into_response(),
        ),
        Ok(None) => secured(error::respond(path, StatusCode::NOT_FOUND, "unknown link")),
        Err(err) => secured(failed(&err)),
    }
}

async fn playlist(web: &Web, streamer: &dyn Streamer, nav: &Neighbours) -> Value {
    json!({
        "token": nav.playlist,
        "name": nav.name,
        "index": nav.index,
        "total": nav.total,
        "prev": neighbour(web, streamer, nav.prev.as_deref()).await,
        "next": neighbour(web, streamer, nav.next.as_deref()).await,
    })
}

async fn neighbour(web: &Web, streamer: &dyn Streamer, token: Option<&str>) -> Option<Value> {
    let token = token?;
    let stream = web.core.stream_resolve(token).await.ok()??;
    let name = streamer.media(stream.message).await.ok()?.name;
    let name = if name.is_empty() { "Untitled".to_owned() } else { name };
    Some(json!({ "token": token, "name": name }))
}
