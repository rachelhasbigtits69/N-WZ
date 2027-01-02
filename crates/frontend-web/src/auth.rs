//! Who is calling a web request. `Viewer`: a browser session cookie's caller, never from `initData`, which can't be
//! ended; `Bearer`: an API token's caller and scope; `routes`: login, account, tasks and panel pages.

use axum::Router;
use axum::extract::FromRequestParts;
use axum::http::StatusCode;
use axum::http::request::Parts;
use rmlx_types::{Actor, TokenScope};

use crate::state::Web;

pub mod csrf;
pub mod init_data;
pub mod password;
pub mod session;
pub mod token;
pub mod widget;

#[derive(Debug, Clone)]
pub struct Viewer {
    pub actor: Actor,
    pub csrf: Option<String>,
}

#[derive(Debug, Clone, Copy)]
pub struct Bearer {
    pub actor: Actor,
    pub scope: TokenScope,
    pub id: u64,
}

impl FromRequestParts<Web> for Viewer {
    type Rejection = StatusCode;

    async fn from_request_parts(parts: &mut Parts, state: &Web) -> Result<Self, StatusCode> {
        if let Some(cookie) = session::cookie(&parts.headers) {
            return session::viewer(cookie, state).await;
        }
        Err(StatusCode::UNAUTHORIZED)
    }
}

impl FromRequestParts<Web> for Bearer {
    type Rejection = StatusCode;

    async fn from_request_parts(parts: &mut Parts, state: &Web) -> Result<Self, StatusCode> {
        token::bearer(parts, state).await
    }
}

pub fn routes() -> Router<Web> {
    Router::new()
        .merge(crate::pages::login::routes())
        .merge(crate::pages::account::routes())
        .merge(crate::pages::tasks::routes())
        .merge(crate::pages::panel::routes())
}
