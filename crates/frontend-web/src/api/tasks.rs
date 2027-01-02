//! `/api/v1/tasks`: submit, list, cancel and force-start. `submit`: reads the flag string as `/mirror` does; `list`,
//! `wants_all`: own or all tasks; `own_or_admin`: others' tasks need admin scope. Sources, destinations and flags
//! never reach a response, since links can hold credentials.

use std::collections::HashMap;

use axum::Json;
use axum::Router;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::{delete, post};
use rmlx_engine::args::{self, task::BadFlag};
use rmlx_engine::core::tasks::{TaskInfo, TaskJson};
use rmlx_types::{Origin, TaskId, TaskSpec};
use serde::Deserialize;
use serde_json::json;

use super::scope::{self, Op};
use super::{ApiError, ApiResult};
use crate::auth::Bearer;
use crate::state::Web;

#[cfg(test)]
mod tests;

pub fn routes() -> Router<Web> {
    Router::new()
        .route("/tasks", post(submit).get(list))
        .route("/tasks/{id}", delete(cancel))
        .route("/tasks/{id}/force", post(force))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SubmitBody {
    link: String,
    #[serde(default)]
    args: String,
}

async fn submit(State(web): State<Web>, bearer: Bearer, Json(body): Json<SubmitBody>) -> ApiResult<impl IntoResponse> {
    scope::require(&bearer, Op::Submit)?;
    let parsed = args::parse(&body.args);
    let mapped = parsed.task(false).map_err(|_| ApiError(StatusCode::BAD_REQUEST, BadFlag::KEY.to_owned()))?;
    let link = if body.link.is_empty() { parsed.link } else { body.link };
    let source =
        args::link::classify(&link).ok_or_else(|| ApiError(StatusCode::BAD_REQUEST, "web_api.bad_link".to_owned()))?;
    let (up, category) = (parsed.flags.contains_key("-up"), mapped.opts.category.as_deref());
    let dest = web.core.mirror_dest(bearer.actor.user, mapped.dest, up, category).await?;
    let spec = TaskSpec {
        owner: bearer.actor.user,
        origin: Origin::Api { token: bearer.id },
        source,
        engine: mapped.engine,
        opts: mapped.opts,
        dest,
    };
    let id = web.core.submit(&bearer.actor, None, spec).await?;
    Ok((StatusCode::CREATED, Json(json!({ "id": id.0 }))))
}

fn wants_all(query: &HashMap<String, String>) -> bool {
    query.get("all").is_some_and(|value| value != "false" && value != "0")
}

async fn list(
    State(web): State<Web>,
    bearer: Bearer,
    Query(query): Query<HashMap<String, String>>,
) -> ApiResult<Json<Vec<TaskJson>>> {
    scope::require(&bearer, Op::ListTasks)?;
    let all = wants_all(&query);
    if all {
        scope::require(&bearer, Op::ListAllTasks)?;
    }
    let tasks = web.core.list(&bearer.actor, None, all).await?;
    Ok(Json(tasks.iter().map(TaskInfo::json).collect()))
}

fn own_or_admin(web: &Web, bearer: &Bearer, id: u64) -> ApiResult<()> {
    if let Some(task) = web.core.task(TaskId(id))
        && task.owner != bearer.actor.user
    {
        scope::require(bearer, Op::OthersTasks)?;
    }
    Ok(())
}

async fn cancel(State(web): State<Web>, bearer: Bearer, Path(id): Path<u64>) -> ApiResult<StatusCode> {
    scope::require(&bearer, Op::Cancel)?;
    own_or_admin(&web, &bearer, id)?;
    web.core.cancel(&bearer.actor, None, TaskId(id)).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn force(State(web): State<Web>, bearer: Bearer, Path(id): Path<u64>) -> ApiResult<StatusCode> {
    scope::require(&bearer, Op::Force)?;
    own_or_admin(&web, &bearer, id)?;
    web.core.force_start(&bearer.actor, None, TaskId(id), None).await?;
    Ok(StatusCode::NO_CONTENT)
}
