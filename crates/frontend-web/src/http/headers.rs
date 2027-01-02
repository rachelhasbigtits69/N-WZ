//! Security headers on every response. `apply`: sets each only if the route didn't; `csp`: the content policy, with no
//! inline script; `selector`: the one page Telegram may frame; `origin_of`: a safe stream base origin.

use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, header};
use axum::middleware::Next;
use axum::response::Response;

use crate::http::Live;

pub async fn apply(State(live): State<Live>, req: Request, next: Next) -> Response {
    let path = req.uri().path().to_owned();
    let mut response = next.run(req).await;
    let base = (live.stream_base)();
    let headers = response.headers_mut();
    if let Ok(value) = HeaderValue::try_from(csp(&path, base.as_deref())) {
        set(headers, header::CONTENT_SECURITY_POLICY, value);
    }
    set(headers, header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    set(headers, header::REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    if !selector(&path) {
        set(headers, header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    }
    response
}

fn selector(path: &str) -> bool {
    path == "/app/files" || path.starts_with("/app/files/")
}

fn set(headers: &mut HeaderMap, name: HeaderName, value: HeaderValue) {
    if !headers.contains_key(&name) {
        headers.insert(name, value);
    }
}

pub fn csp(path: &str, stream_base: Option<&str>) -> String {
    let origin = stream_base.and_then(origin_of);
    let mut csp = String::from("default-src 'none'; script-src 'self'");
    if selector(path) {
        csp.push_str(" https://telegram.org");
    }
    csp.push_str(
        "; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; font-src 'self'; media-src 'self' blob:",
    );
    push_origin(&mut csp, origin.as_deref());
    csp.push_str("; connect-src 'self'");
    push_origin(&mut csp, origin.as_deref());
    csp.push_str("; base-uri 'none'; form-action 'self'; frame-ancestors ");
    if selector(path) {
        csp.push_str("https://web.telegram.org https://*.telegram.org");
    } else {
        csp.push_str("'none'");
    }
    csp
}

fn push_origin(csp: &mut String, origin: Option<&str>) {
    if let Some(origin) = origin {
        csp.push(' ');
        csp.push_str(origin);
    }
}

fn origin_of(base: &str) -> Option<String> {
    let (scheme, rest) =
        ["https://", "http://"].into_iter().find_map(|scheme| base.strip_prefix(scheme).map(|rest| (scheme, rest)))?;
    let authority = rest.find(['/', '?', '#']).map_or(rest, |end| &rest[..end]);
    if authority.is_empty()
        || !authority.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':' | '[' | ']'))
    {
        return None;
    }
    Some(format!("{scheme}{authority}"))
}
