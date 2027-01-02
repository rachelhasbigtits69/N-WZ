//! The torrent and NZB file selector's routes. `page`: the static page; `torrent`: the data route, proven by
//! `initData` or the prompt's link secret, never a session cookie, so it needs no CSRF; `no_store`: responses are
//! never cached.

use axum::Router;
use axum::body::Bytes;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, HeaderValue, Method, header};
use axum::response::Response;
use axum::routing::get;
use serde::Deserialize;
use serde_json::json;

use crate::http::client_ip::ClientIp;
use crate::state::Web;

mod answer;
mod tree;

#[cfg(test)]
mod tests;

const PATH: &str = "/app/files/torrent";

#[derive(Deserialize)]
struct Args {
    prompt: Option<String>,
    mode: Option<String>,
    key: Option<String>,
}

pub fn routes() -> Router<Web> {
    Router::new().route("/app/files", get(page)).route("/app/files/torrent", get(torrent).post(torrent))
}

async fn page(State(web): State<Web>) -> Response {
    crate::pages::site(&json!({ "name": &*web.name }))
}

async fn torrent(
    State(web): State<Web>,
    method: Method,
    headers: HeaderMap,
    ip: Result<ClientIp, axum::http::StatusCode>,
    Query(args): Query<Args>,
    body: Bytes,
) -> Response {
    no_store(answer::handle(&web, &method, &headers, ip.ok().map(|ip| ip.0), &args, &body).await)
}

fn no_store(mut response: Response) -> Response {
    response.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}
