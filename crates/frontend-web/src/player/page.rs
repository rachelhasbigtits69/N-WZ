//! The player and playlist pages, whose scripts read the token from the path. `xstrm`, `playlist`: the pages; `page`:
//! renders one; `own_csp`: the server policy widened for posters and the software decoder.

use axum::extract::{Path, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::Response;
use serde_json::json;

use crate::error;
use crate::http::headers::csp;
use crate::pages;
use crate::state::Web;
use crate::stream::token_ok;

const AVPLAYER: &str = "https://cdn.jsdelivr.net/npm/@libmedia/avplayer@1.3.1/";
const DECODERS: &str = "https://cdn.jsdelivr.net/gh/zhaohappy/libmedia@1.3.1/dist/";

pub(super) async fn xstrm(State(web): State<Web>, Path(token): Path<String>) -> Response {
    page(&web, &format!("/xstrm/{token}"), &token, true)
}

pub(super) async fn playlist(State(web): State<Web>, Path(token): Path<String>) -> Response {
    page(&web, &format!("/playlist/{token}"), &token, false)
}

fn page(web: &Web, path: &str, token: &str, player: bool) -> Response {
    if !token_ok(token) {
        return error::respond(path, StatusCode::NOT_FOUND, "unknown link");
    }
    let base = web.core.stream_base();
    let values = json!({ "name": &*web.name, "stream_base": base.as_deref().unwrap_or_default() });
    let mut response = if player { pages::html("xstrm.html", values) } else { pages::site(&values) };
    if let Ok(value) = HeaderValue::try_from(own_csp(path, base.as_deref(), player)) {
        response.headers_mut().insert(header::CONTENT_SECURITY_POLICY, value);
    }
    response
}

fn own_csp(path: &str, stream_base: Option<&str>, player: bool) -> String {
    let mut csp =
        csp(path, stream_base).replace("img-src 'self' data: blob:", "img-src 'self' data: blob: https: http:");
    if player {
        csp = csp
            .replace("script-src 'self'", &format!("script-src 'self' blob: 'wasm-unsafe-eval' {AVPLAYER}"))
            .replace("connect-src 'self'", &format!("connect-src 'self' {AVPLAYER} {DECODERS}"));
        csp.push_str("; worker-src blob:");
    }
    csp
}
