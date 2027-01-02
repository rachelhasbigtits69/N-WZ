//! Owner-only proxy to the qBittorrent and SABnzbd web UIs, under `DAEMON_WEB_UI`; qBittorrent's not under
//! `DISABLE_QBIT` or `DISABLE_TORRENTS`. The request never picks the upstream; no browser credentials go to the daemon
//! and it sets no cookie here. `proxy`, `send`: forward; `safe_path`: blocks path climbing; `reply`: strips headers;
//! `policy`: confines page scripts to the UI's own path, where SABnzbd's page also needs `eval` and a built-in font;
//! `rewrite_location`: keeps redirects under the prefix.

use std::net::SocketAddr;
use std::sync::{Mutex, PoisonError};

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::any;
use percent_encoding::percent_decode_str;
use rmlx_net::{Client, Url};
use rmlx_types::{OptionValue, Upstream};

use crate::auth::{Viewer, csrf};
use crate::error;
use crate::state::Web;

#[cfg(test)]
mod tests;

const BODY_CAP: usize = 16 * 1024 * 1024;
const REPLY_CAP: usize = 64 * 1024 * 1024;

const HOP: &[&str] = &[
    "connection",
    "keep-alive",
    "proxy-authenticate",
    "proxy-authorization",
    "te",
    "trailer",
    "transfer-encoding",
    "upgrade",
];
const PRIVATE: &[&str] =
    &["host", "cookie", "authorization", "origin", "referer", "content-length", "forwarded", "x-real-ip"];

pub fn routes() -> Router<Web> {
    Router::new()
        .route("/qbit", any(qbit))
        .route("/qbit/", any(qbit))
        .route("/qbit/{*path}", any(qbit))
        .route("/nzb", any(nzb))
        .route("/nzb/", any(nzb))
        .route("/nzb/{*path}", any(nzb))
}

async fn qbit(State(web): State<Web>, viewer: Result<Viewer, StatusCode>, req: Request) -> Response {
    proxy(&web, "qbit", viewer, req).await
}

async fn nzb(State(web): State<Web>, viewer: Result<Viewer, StatusCode>, req: Request) -> Response {
    proxy(&web, "nzb", viewer, req).await
}

async fn proxy(web: &Web, name: &'static str, viewer: Result<Viewer, StatusCode>, req: Request) -> Response {
    let path = req.uri().path().to_owned();
    let refuse = |status, detail| error::respond(&path, status, detail);
    let on = |key| web.core.setting(key) == Some(OptionValue::Bool(true));
    let off = name == "qbit" && (on("DISABLE_QBIT") || on("DISABLE_TORRENTS"));
    if off || web.core.setting("DAEMON_WEB_UI") != Some(OptionValue::Bool(true)) {
        return refuse(StatusCode::NOT_FOUND, "Not Found");
    }
    let viewer = match viewer {
        Ok(viewer) => viewer,
        Err(status) => return refuse(status, "Unauthorized"),
    };
    if web.core.allow_ops(&viewer.actor, None, &["daemon_ui"]).await.is_err() {
        return refuse(StatusCode::FORBIDDEN, "Forbidden");
    }
    let Some(ui) = web.daemons.iter().find(|ui| ui.name() == name) else {
        return refuse(StatusCode::SERVICE_UNAVAILABLE, "Not available");
    };
    let (parts, body) = req.into_parts();
    let Some(rest) = path.strip_prefix(&format!("/{name}/")) else {
        return Redirect::permanent(&format!("/{name}/")).into_response();
    };
    let front = rest.is_empty() && parts.method == Method::GET && parts.uri.query().is_none();
    if !front && !csrf::same_origin(&parts.headers) {
        return refuse(StatusCode::FORBIDDEN, "Cross-site request refused");
    }
    let Some(rest) = safe_path(rest) else {
        return refuse(StatusCode::BAD_REQUEST, "Invalid path");
    };
    let Ok(body) = to_bytes(body, BODY_CAP).await else {
        return refuse(StatusCode::PAYLOAD_TOO_LARGE, "Payload too large");
    };
    let upstream = match ui.upstream().await {
        Ok(upstream) => upstream,
        Err(error) => {
            tracing::warn!(%error, "the {name} web UI isn't available");
            return refuse(StatusCode::BAD_GATEWAY, "Bad gateway");
        }
    };
    let Ok(mut url) = Url::parse(&format!("http://{}/{rest}", upstream.addr)) else {
        return refuse(StatusCode::BAD_GATEWAY, "Bad gateway");
    };
    url.set_query(parts.uri.query());
    let host = web
        .core
        .base_url()
        .as_deref()
        .and_then(authority)
        .or_else(|| parts.headers.get(header::HOST).and_then(|value| value.to_str().ok()).and_then(authority));
    match send(&upstream, parts.method, url, &parts.headers, body).await {
        Ok(answer) => reply(answer, upstream.addr, name, host.as_deref()),
        Err(error) => {
            tracing::warn!(%error, "the {name} web UI didn't answer");
            refuse(StatusCode::BAD_GATEWAY, "Bad gateway")
        }
    }
}

fn safe_path(raw: &str) -> Option<String> {
    let path = percent_decode_str(raw).decode_utf8().ok()?;
    let ok = path.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'/' | b'-'));
    (ok && !path.split('/').any(|segment| segment == "..")).then(|| path.into_owned())
}

fn client(addr: SocketAddr) -> Result<Client, rmlx_net::Error> {
    static CACHE: Mutex<Option<(SocketAddr, Client)>> = Mutex::new(None);
    let mut cache = CACHE.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((cached, client)) = &*cache
        && *cached == addr
    {
        return Ok(client.clone());
    }
    let client = Client::trusted_no_follow(addr)?;
    *cache = Some((addr, client.clone()));
    Ok(client)
}

struct Answer {
    status: StatusCode,
    headers: HeaderMap,
    body: Vec<u8>,
}

async fn send(
    upstream: &Upstream,
    method: Method,
    url: Url,
    headers: &HeaderMap,
    body: bytes::Bytes,
) -> Result<Answer, String> {
    let mut request = rmlx_net::Request::new(method, url);
    let out = request.headers_mut();
    for (name, value) in headers {
        let kept = !HOP.contains(&name.as_str()) && !PRIVATE.contains(&name.as_str());
        if kept && !name.as_str().starts_with("x-forwarded-") {
            out.append(name.clone(), value.clone());
        }
    }
    let origin = format!("http://{}", upstream.addr);
    for (name, value) in [(header::ORIGIN, origin.clone()), (header::REFERER, format!("{origin}/"))] {
        if let Ok(value) = HeaderValue::from_str(&value) {
            out.insert(name, value);
        }
    }
    for (name, secret) in &upstream.headers {
        if let (Ok(name), Ok(mut value)) = (name.parse::<header::HeaderName>(), HeaderValue::from_str(secret.expose()))
        {
            value.set_sensitive(true);
            out.insert(name, value);
        }
    }
    if !body.is_empty() {
        *request.body_mut() = Some(body.into());
    }
    let mut response =
        client(upstream.addr).map_err(|e| e.to_string())?.execute(request).await.map_err(|e| e.to_string())?;
    let (status, headers) = (response.status(), response.headers().clone());
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|e| e.to_string())? {
        body.extend_from_slice(&chunk);
        if body.len() > REPLY_CAP {
            return Err("the reply is too large".into());
        }
    }
    Ok(Answer { status, headers, body })
}

const POLICIES: &[&str] =
    &["content-security-policy", "x-frame-options", "cross-origin-opener-policy", "referrer-policy"];

fn reply(answer: Answer, addr: SocketAddr, name: &str, host: Option<&str>) -> Response {
    let mut response = Response::new(Body::from(answer.body));
    *response.status_mut() = answer.status;
    for (key, value) in &answer.headers {
        let skip = HOP.contains(&key.as_str())
            || POLICIES.contains(&key.as_str())
            || *key == header::CONTENT_LENGTH
            || *key == header::SET_COOKIE;
        if skip {
            continue;
        }
        let value = if *key == header::LOCATION { rewrite_location(value, addr, name) } else { value.clone() };
        response.headers_mut().append(key.clone(), value);
    }
    let headers = response.headers_mut();
    if let Ok(value) = HeaderValue::from_str(&policy(host, name)) {
        headers.insert(header::CONTENT_SECURITY_POLICY, value);
    }
    headers.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("SAMEORIGIN"));
    headers.insert("cross-origin-opener-policy", HeaderValue::from_static("same-origin"));
    response
}

fn policy(host: Option<&str>, name: &str) -> String {
    let own = host.map_or_else(|| "'self'".to_owned(), |host| format!("{host}/{name}/"));
    let (eval, font) = if name == "nzb" { (" 'unsafe-eval'", " data:") } else { ("", "") };
    format!(
        "default-src 'none'; script-src {own} 'unsafe-inline'{eval}; style-src {own} 'unsafe-inline'; \
         img-src {own} data:; font-src {own}{font}; connect-src {own}; manifest-src {own}; \
         frame-src {own} blob:; worker-src 'none'; object-src 'none'; base-uri 'none'; form-action {own}; frame-ancestors 'self'"
    )
}

fn authority(url: &str) -> Option<String> {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let clean = !authority.is_empty()
        && authority.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':' | '[' | ']'));
    clean.then(|| authority.to_ascii_lowercase())
}

fn rewrite_location(value: &HeaderValue, addr: SocketAddr, name: &str) -> HeaderValue {
    let rewritten = value.to_str().ok().and_then(|location| {
        let url = Url::parse(&format!("http://{addr}/")).ok()?.join(location).ok()?;
        let own = matches!(url.host_str(), Some("localhost" | "127.0.0.1"))
            && url.port_or_known_default() == Some(addr.port());
        let query = url.query().map(|q| format!("?{q}")).unwrap_or_default();
        own.then(|| format!("/{name}{}{query}", url.path()))
    });
    let location = rewritten.unwrap_or_else(|| format!("/{name}/"));
    HeaderValue::from_str(&location).unwrap_or_else(|_| HeaderValue::from_static("/"))
}
