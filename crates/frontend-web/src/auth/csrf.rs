//! Cross-site request rules. `given`: the request's CSRF token from form field or header; `check`: constant-time
//! match, required on every state-changing cookie route; `same_origin`: the browser's own signals, for POSTs with no
//! session yet.

use axum::http::{HeaderMap, StatusCode, header};
use rmlx_engine::access::secret;

use super::Viewer;

pub const HEADER: &str = "x-csrf-token";

pub fn given<'a>(headers: &'a HeaderMap, form: Option<&'a str>) -> Option<&'a str> {
    form.or_else(|| headers.get(HEADER).and_then(|value| value.to_str().ok()))
}

pub fn check(viewer: &Viewer, given: Option<&str>) -> Result<(), StatusCode> {
    match (&viewer.csrf, given) {
        (None, _) => Ok(()),
        (Some(expected), Some(given)) if secret::same(expected, given) => Ok(()),
        _ => Err(StatusCode::FORBIDDEN),
    }
}

pub fn same_origin(headers: &HeaderMap) -> bool {
    if let Some(site) = headers.get("sec-fetch-site") {
        return site == "same-origin" || site == "none";
    }
    let Some(origin) = headers.get(header::ORIGIN).and_then(|value| value.to_str().ok()) else {
        return true;
    };
    let host = headers.get(header::HOST).and_then(|value| value.to_str().ok());
    origin.split_once("://").is_some_and(|(_, rest)| host == Some(rest))
}
