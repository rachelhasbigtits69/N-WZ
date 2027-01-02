//! Error responses, as JSON under API paths and as small HTML pages elsewhere. `is_api`: which paths; `respond`:
//! builds one; `internal`: a 500 that never shows its cause; `not_found`: the fallback; `escape`: HTML escaping.

use axum::http::{StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};

const PAGE: &str = r#"<!doctype html>
<html lang="en">
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>__WHAT__</title>
<link rel="icon" href="/assets/logo.svg">
<link rel="stylesheet" href="/assets/theme.css">
<script src="/assets/theme.js"></script>
<body style="margin:0;min-height:100dvh;display:grid;place-content:center;justify-items:center;gap:1rem;padding:1.5rem;box-sizing:border-box;background:var(--bg);color:var(--text);font-family:var(--font);text-align:center">
<img src="/assets/logo.svg" alt="" width="56" height="56">
<h1>__WHAT__</h1>
<a href="/" style="color:var(--accent-text)">Go to the home page</a>
"#;

pub fn is_api(path: &str) -> bool {
    path.starts_with("/app/files/")
        || path.starts_with("/api/")
        || path.starts_with("/stream/")
        || path.starts_with("/dl/")
}

fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#x27;"),
            _ => out.push(c),
        }
    }
    out
}

pub fn respond(path: &str, status: StatusCode, detail: &str) -> Response {
    if is_api(path) {
        (status, [(header::CONTENT_TYPE, "application/json")], serde_json::json!({"error": detail}).to_string())
            .into_response()
    } else {
        (
            status,
            [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
            PAGE.replace("__WHAT__", &format!("{}: {}", status.as_u16(), escape(detail))),
        )
            .into_response()
    }
}

pub fn internal(path: &str) -> Response {
    respond(path, StatusCode::INTERNAL_SERVER_ERROR, "Internal server error")
}

pub async fn not_found(uri: Uri) -> Response {
    respond(uri.path(), StatusCode::NOT_FOUND, "Not Found")
}
