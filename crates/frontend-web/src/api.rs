//! The `/api/v1` routes, where a bearer token names the caller and its scope is checked before any core call.
//! `routes`: merges them; `ApiError`: a status and i18n key, never a core error's text, which can hold secrets.

use axum::Router;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use rmlx_engine::access::auth::AuthError;
use rmlx_engine::config::settings::ConfigError;
use rmlx_engine::core::CoreError;
use rmlx_engine::runtime::prompts::AnswerError;

use crate::state::Web;

pub mod audit;
pub mod events;
pub mod plugins;
pub mod prompts;
pub mod scope;
pub mod settings;
pub mod tasks;
#[cfg(test)]
pub(crate) mod testing;
#[cfg(test)]
mod tests;

pub fn routes() -> Router<Web> {
    let api = tasks::routes()
        .merge(prompts::routes())
        .merge(settings::routes())
        .merge(plugins::routes())
        .merge(audit::routes())
        .merge(events::routes());
    Router::new().nest("/api/v1", api)
}

#[derive(Debug)]
pub struct ApiError(StatusCode, String);

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        crate::error::respond("/api/v1", self.0, &self.1)
    }
}

impl From<CoreError> for ApiError {
    fn from(error: CoreError) -> Self {
        let key = error.key().to_owned();
        match &error {
            CoreError::Auth(AuthError::Store(_)) => {
                tracing::warn!(%error, "the auth store failed");
                Self(StatusCode::INTERNAL_SERVER_ERROR, key)
            }
            CoreError::Auth(_) => Self(StatusCode::FORBIDDEN, key),
            CoreError::Answer(AnswerError::Ended) => Self(StatusCode::NOT_FOUND, key),
            CoreError::Answer(AnswerError::Invalid) => Self(StatusCode::BAD_REQUEST, key),
            CoreError::NoTask => Self(StatusCode::NOT_FOUND, key),
            CoreError::Closing => Self(StatusCode::SERVICE_UNAVAILABLE, key),
            CoreError::Config(ConfigError::Unknown(_)) => Self(StatusCode::NOT_FOUND, key),
            CoreError::Config(ConfigError::Locked(_)) => Self(StatusCode::FORBIDDEN, key),
            CoreError::Config(ConfigError::Invalid(_)) => Self(StatusCode::BAD_REQUEST, key),
            CoreError::Refused(refusal) => Self(
                match refusal.key {
                    "core.plugin" | "prompt.bad_rename" => StatusCode::BAD_REQUEST,
                    _ => StatusCode::FORBIDDEN,
                },
                key,
            ),
            CoreError::Registry(_) => Self(StatusCode::BAD_REQUEST, key),
            CoreError::Upload(_) => Self(StatusCode::BAD_REQUEST, key),
            CoreError::NoPlugins => Self(StatusCode::NOT_IMPLEMENTED, key),
            CoreError::PluginChoose(_) => Self(StatusCode::CONFLICT, key),
            CoreError::Update(_) => Self(StatusCode::SERVICE_UNAVAILABLE, key),
            CoreError::Config(_) | CoreError::Random(_) | CoreError::UnknownOp(_) => {
                tracing::warn!(%error, "the core is unavailable");
                Self(StatusCode::INTERNAL_SERVER_ERROR, "core.unavailable".to_owned())
            }
        }
    }
}

pub type ApiResult<T> = Result<T, ApiError>;
