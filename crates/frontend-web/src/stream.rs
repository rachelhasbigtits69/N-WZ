//! The `/stream`, `/dl` and `/api/stream` routes, where the URL token is the whole proof. `token_ok`: token shape;
//! `find`: the stream record; `play`, `download`: inline or attached; `file`: the shared handler.

use std::time::{SystemTime, UNIX_EPOCH};

use axum::Router;
use axum::extract::{Path, Request, State};
use axum::http::StatusCode;
use axum::response::Response;
use axum::routing::get;
use rmlx_store::Stream;

use crate::error;
use crate::state::Web;
use crate::stream::serve::{Kind, Target, no_client, secured, serve};

mod meta;
mod range;
pub(crate) mod serve;

#[cfg(test)]
mod tests;

pub fn routes() -> Router<Web> {
    Router::new()
        .route("/stream/{token}", get(play).head(play))
        .route("/dl/{token}", get(download).head(download))
        .route("/api/stream/{token}", get(meta::meta))
}

pub(crate) fn token_ok(token: &str) -> bool {
    (4..=32).contains(&token.len()) && token.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

pub(crate) async fn find(web: &Web, token: &str, path: &str) -> Result<Stream, Response> {
    let unknown = || secured(error::respond(path, StatusCode::NOT_FOUND, "unknown link"));
    if !token_ok(token) {
        return Err(unknown());
    }
    match web.core.stream_resolve(token).await {
        Ok(stream) => stream.ok_or_else(unknown),
        Err(err) => {
            tracing::error!(%err, "stream link lookup failed");
            Err(secured(error::internal(path)))
        }
    }
}

pub(crate) fn unix(now: SystemTime) -> u64 {
    now.duration_since(UNIX_EPOCH).map_or(0, |passed| passed.as_secs())
}

async fn play(State(web): State<Web>, Path(token): Path<String>, request: Request) -> Response {
    file(web, Kind::Play, &token, request).await
}

async fn download(State(web): State<Web>, Path(token): Path<String>, request: Request) -> Response {
    file(web, Kind::Download, &token, request).await
}

async fn file(web: Web, kind: Kind, token: &str, request: Request) -> Response {
    let (parts, _) = request.into_parts();
    let path = parts.uri.path().to_owned();
    let stream = match find(&web, token, &path).await {
        Ok(stream) => stream,
        Err(answer) => return answer,
    };
    let Some(streamer) = web.streamer.as_deref() else {
        return secured(no_client());
    };
    let target = Target { message: stream.message, expires: stream.expires };
    serve(streamer, target, unix(web.clock.now()), kind, &parts.method, &parts.headers).await
}
