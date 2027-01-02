//! CORS, off unless `CORS_ORIGINS` lists the origin. `layer`: only listed origins, never a wildcard, since requests
//! carry cookies; `allowed`: exact match of an http or https origin.

use std::time::Duration;

use axum::http::{HeaderName, Method, header};
use tower_http::cors::{AllowOrigin, CorsLayer};

use crate::http::Live;

pub fn layer(live: Live) -> CorsLayer {
    CorsLayer::new()
        .allow_origin(AllowOrigin::predicate(move |origin, _parts| {
            let Ok(text) = origin.to_str() else { return false };
            live.strings("CORS_ORIGINS").iter().any(|entry| allowed(entry, text))
        }))
        .allow_credentials(true)
        .allow_methods([Method::GET, Method::POST, Method::PUT, Method::PATCH, Method::DELETE, Method::OPTIONS])
        .allow_headers([
            header::AUTHORIZATION,
            header::CONTENT_TYPE,
            HeaderName::from_static("x-csrf-token"),
            HeaderName::from_static("x-telegram-init-data"),
            HeaderName::from_static("mcp-protocol-version"),
            HeaderName::from_static("mcp-method"),
            HeaderName::from_static("mcp-name"),
        ])
        .max_age(Duration::from_secs(600))
}

pub(crate) fn allowed(entry: &str, origin: &str) -> bool {
    let entry = entry.strip_suffix('/').unwrap_or(entry);
    (entry.starts_with("http://") || entry.starts_with("https://")) && entry == origin
}
