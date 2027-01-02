//! `POST /api/v1/prompts/{id}`. `answer`: answers a pending prompt; the body is never logged, since it can be a
//! passphrase.

use axum::Json;
use axum::Router;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::post;
use rmlx_types::{Answer, PromptId};

use super::ApiResult;
use super::scope::{self, Op};
use crate::auth::Bearer;
use crate::state::Web;

#[cfg(test)]
mod tests;

pub fn routes() -> Router<Web> {
    Router::new().route("/prompts/{id}", post(answer))
}

async fn answer(
    State(web): State<Web>,
    bearer: Bearer,
    Path(id): Path<u64>,
    Json(body): Json<Answer>,
) -> ApiResult<StatusCode> {
    scope::require(&bearer, Op::Answer)?;
    let pending = web.core.prompt(&bearer.actor, None, PromptId(id)).await?;
    if web.core.task(pending.task).is_some_and(|t| t.owner != bearer.actor.user) {
        scope::require(&bearer, Op::OthersTasks)?;
    }
    web.core.answer(&bearer.actor, None, PromptId(id), body).await?;
    Ok(StatusCode::NO_CONTENT)
}
