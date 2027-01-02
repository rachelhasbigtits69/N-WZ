//! The browser session cookie `__Host-rmlx`, whose value is never logged or stored whole. `cookie`: reads it;
//! `set_cookie`, `clear_cookie`: start and end a session; `secure_base`: whether browsers keep it for this base URL;
//! `viewer`: the session's caller.

use axum::http::header::InvalidHeaderValue;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};

use super::Viewer;
use crate::state::Web;

pub const COOKIE: &str = "__Host-rmlx";

const MAX: usize = 128;

#[must_use]
pub fn cookie(headers: &HeaderMap) -> Option<&str> {
    for header in headers.get_all(header::COOKIE) {
        let Ok(pairs) = header.to_str() else { continue };
        for pair in pairs.split(';') {
            if let Some((name, value)) = pair.trim().split_once('=')
                && name == COOKIE
                && value.len() <= MAX
            {
                return Some(value);
            }
        }
    }
    None
}

pub fn set_cookie(value: &str) -> Result<HeaderValue, InvalidHeaderValue> {
    HeaderValue::from_str(&format!("{COOKIE}={value}; Path=/; Max-Age=2592000; HttpOnly; Secure; SameSite=Lax"))
}

#[must_use]
pub fn clear_cookie() -> HeaderValue {
    HeaderValue::from_static("__Host-rmlx=; Path=/; Max-Age=0; HttpOnly; Secure; SameSite=Lax")
}

#[must_use]
pub fn secure_base(web: &Web) -> bool {
    match web.core.base_url() {
        Some(url) => {
            url.starts_with("https://") || url.starts_with("http://localhost") || url.starts_with("http://127.0.0.1")
        }
        None => false,
    }
}

pub(crate) async fn viewer(cookie: &str, web: &Web) -> Result<Viewer, StatusCode> {
    match web.core.session(cookie).await {
        Ok(Some(session)) => Ok(Viewer { actor: session.actor, csrf: Some(session.csrf) }),
        Ok(None) => Err(StatusCode::UNAUTHORIZED),
        Err(error) => {
            tracing::warn!(%error, "looking up a session failed");
            Err(StatusCode::INTERNAL_SERVER_ERROR)
        }
    }
}
