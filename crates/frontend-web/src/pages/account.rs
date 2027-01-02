//! The `/account` page for the caller's own sessions and API tokens. `page`: renders them, showing a new token once;
//! `end`, `create`, `revoke`: CSRF-checked forms; `failed`: core refusals in English.

use axum::Form;
use axum::Router;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use rmlx_engine::access::secret;
use rmlx_engine::clock;
use rmlx_engine::core::CoreError;
use rmlx_types::TokenScope;
use serde::Deserialize;
use serde_json::json;

use super::login::{no_store, now, refused};
use crate::auth::{Viewer, csrf, session};
use crate::{error, state::Web};

fn when(at: u64) -> String {
    let time = std::time::UNIX_EPOCH.checked_add(std::time::Duration::from_secs(at)).unwrap_or(std::time::UNIX_EPOCH);
    clock::local(time, "UTC").strftime("%Y-%m-%d %H:%M UTC").to_string()
}

fn maybe(at: Option<u64>) -> String {
    at.map_or_else(|| "never".to_owned(), when)
}

fn scope(scope: TokenScope) -> &'static str {
    match scope {
        TokenScope::Read => "read",
        TokenScope::Tasks => "tasks",
        TokenScope::Settings => "settings",
        TokenScope::Admin => "admin",
    }
}

fn meaning(key: &str) -> &'static str {
    match key {
        "web_auth.no_session" => "No such session.",
        "web_auth.no_token" => "No such token.",
        _ => "Not allowed.",
    }
}

fn forbidden(path: &str) -> Response {
    refused(path, StatusCode::FORBIDDEN, "Forbidden")
}

fn bad(path: &str) -> Response {
    refused(path, StatusCode::BAD_REQUEST, "Bad Request")
}

fn failed(path: &str, error: CoreError) -> Response {
    match error {
        CoreError::Refused(refusal) => refused(path, StatusCode::FORBIDDEN, meaning(refusal.key)),
        error => {
            tracing::warn!(%error, "the account page failed");
            error::internal(path)
        }
    }
}

fn see_other(location: &'static str) -> Response {
    (StatusCode::SEE_OTHER, [(header::LOCATION, location), (header::CACHE_CONTROL, "no-store")]).into_response()
}

async fn page(web: &Web, viewer: &Viewer, headers: &HeaderMap, new_token: Option<&str>) -> Response {
    let sessions = match web.core.sessions(&viewer.actor).await {
        Ok(sessions) => sessions,
        Err(error) => return failed("/account", error),
    };
    let tokens = match web.core.tokens(&viewer.actor).await {
        Ok(tokens) => tokens,
        Err(error) => return failed("/account", error),
    };
    let current = session::cookie(headers).map(secret::hash);
    let now = now(web);
    let sessions: Vec<_> = sessions
        .iter()
        .map(|s| {
            json!({
                "hash": s.hash,
                "created": when(s.created),
                "seen": when(s.seen),
                "expires": when(s.expires),
                "current": Some(&s.hash) == current.as_ref(),
            })
        })
        .collect();
    let tokens: Vec<_> = tokens
        .iter()
        .map(|t| {
            json!({
                "id": t.id,
                "name": t.name,
                "scope": scope(t.scope),
                "created": when(t.created),
                "expires": maybe(t.expires),
                "last_used": maybe(t.last_used),
                "expired": t.expires.is_some_and(|expires| now >= expires),
            })
        })
        .collect();
    no_store(super::values(
        headers,
        &json!({
            "csrf": viewer.csrf.as_deref().unwrap_or(""),
            "sessions": sessions,
            "tokens": tokens,
            "new_token": new_token,
        }),
    ))
}

async fn account(web: State<Web>, headers: HeaderMap, viewer: Result<Viewer, StatusCode>) -> Response {
    match viewer {
        Ok(viewer) => page(&web, &viewer, &headers, None).await,
        Err(StatusCode::UNAUTHORIZED) => see_other("/login"),
        Err(_) => error::internal("/account"),
    }
}

#[derive(Deserialize)]
struct End {
    csrf: Option<String>,
    hash: String,
}

async fn end(web: State<Web>, headers: HeaderMap, viewer: Viewer, Form(form): Form<End>) -> Response {
    if csrf::check(&viewer, csrf::given(&headers, form.csrf.as_deref())).is_err() {
        return forbidden("/account/sessions/end");
    }
    match web.core.end_session(&viewer.actor, &form.hash).await {
        Ok(()) => see_other("/account"),
        Err(error) => failed("/account/sessions/end", error),
    }
}

#[derive(Deserialize)]
struct Create {
    csrf: Option<String>,
    name: String,
    scope: String,
    days: String,
}

async fn create(web: State<Web>, headers: HeaderMap, viewer: Viewer, Form(form): Form<Create>) -> Response {
    if csrf::check(&viewer, csrf::given(&headers, form.csrf.as_deref())).is_err() {
        return forbidden("/account/tokens");
    }
    let scope = match form.scope.as_str() {
        "read" => TokenScope::Read,
        "tasks" => TokenScope::Tasks,
        "settings" => TokenScope::Settings,
        "admin" => TokenScope::Admin,
        _ => return bad("/account/tokens"),
    };
    let name = form.name.trim();
    if name.is_empty() || name.chars().count() > 64 {
        return bad("/account/tokens");
    }
    let days = match form.days.as_str() {
        "" => None,
        days => match days.parse::<u64>() {
            Ok(days) if (1..=3650).contains(&days) => Some(days),
            _ => return bad("/account/tokens"),
        },
    };
    match web.core.create_token(&viewer.actor, scope, name, days).await {
        Ok(new) => page(&web, &viewer, &headers, Some(&new.token)).await,
        Err(error) => failed("/account/tokens", error),
    }
}

#[derive(Deserialize)]
struct Revoke {
    csrf: Option<String>,
    id: String,
}

async fn revoke(web: State<Web>, headers: HeaderMap, viewer: Viewer, Form(form): Form<Revoke>) -> Response {
    if csrf::check(&viewer, csrf::given(&headers, form.csrf.as_deref())).is_err() {
        return forbidden("/account/tokens/revoke");
    }
    match web.core.revoke_token(&viewer.actor, &form.id).await {
        Ok(()) => see_other("/account"),
        Err(error) => failed("/account/tokens/revoke", error),
    }
}

pub fn routes() -> Router<Web> {
    Router::new()
        .route("/account", get(account))
        .route("/account/sessions/end", post(end))
        .route("/account/tokens", post(create))
        .route("/account/tokens/revoke", post(revoke))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{Harness, OWNER};
    use axum::body::Body;
    use axum::http::Request;
    use axum::http::header;
    use http_body_util::BodyExt;
    use rmlx_types::Surface;

    async fn body(response: Response) -> String {
        let bytes = response.into_body().collect().await.expect("body").to_bytes();
        String::from_utf8_lossy(&bytes).into_owned()
    }

    #[tokio::test]
    async fn a_token_needs_csrf_and_revokes() {
        let h = Harness::new("BASE_URL = \"https://rmlx.example\"").await;
        let actor = h.actor(OWNER, Surface::Telegram).await;
        let link = h.web.core.web_login(&actor, None).await.expect("link");
        let response = h.send(Request::post(format!("/login/{link}")).body(Body::empty()).expect("request")).await;
        let set = response.headers()[header::SET_COOKIE].to_str().expect("set-cookie");
        let cookie = set.split(';').next().expect("pair").strip_prefix("__Host-rmlx=").expect("value").to_owned();
        let form = |path: &str, form: String| {
            Request::post(path)
                .header(header::COOKIE, format!("{}={cookie}", session::COOKIE))
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(Body::from(form))
                .expect("request")
        };

        let response = h.send(form("/account/tokens", "name=t&scope=read&days=".to_owned())).await;
        assert_eq!(response.status(), StatusCode::FORBIDDEN, "no CSRF token");

        let csrf = h.web.core.session(&cookie).await.expect("session").expect("live").csrf;
        let response = h.send(form("/account/tokens", format!("name=t&scope=read&days=&csrf={csrf}"))).await;
        assert_eq!(response.status(), StatusCode::OK);
        let page = body(response).await;
        let token: String = page[page.find("rmlx_").expect("the token shows once")..]
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
            .collect();
        assert_eq!(h.web.core.bearer(&token).await.expect("bearer").expect("live").1, TokenScope::Read);

        let id = token.strip_prefix("rmlx_").and_then(|rest| rest.split_once('_')).map_or("", |(id, _)| id);
        let response = h.send(form("/account/tokens/revoke", format!("csrf={csrf}&id={id}"))).await;
        assert_eq!(response.status(), StatusCode::SEE_OTHER);
        assert_eq!(response.headers()[header::LOCATION], "/account");
        assert!(h.web.core.bearer(&token).await.expect("bearer").is_none(), "revoked");
    }
}
