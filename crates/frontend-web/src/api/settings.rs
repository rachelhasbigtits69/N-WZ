//! `/api/v1/settings` for the caller's and the bot's settings. Handlers list, read and write each through the core;
//! secrets come back masked, a write never echoes the value, and `null` resets, while a missing `value` is refused.

use axum::Json;
use axum::Router;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::get;
use rmlx_types::OptionValue;
use serde::{Deserialize, Serialize};

use super::ApiResult;
use super::scope::{self, Op};
use crate::auth::Bearer;
use crate::state::Web;

#[cfg(test)]
mod tests;

pub fn routes() -> Router<Web> {
    Router::new()
        .route("/settings/user", get(user_list))
        .route("/settings/user/{key}", get(user_one).put(user_put))
        .route("/settings/bot", get(bot_list))
        .route("/settings/bot/{key}", get(bot_one).put(bot_put))
}

#[derive(Debug, Serialize)]
struct Shown {
    key: String,
    value: Option<OptionValue>,
}

#[derive(Debug, Serialize)]
struct Own {
    key: String,
    value: Option<OptionValue>,
    own: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ValueBody {
    #[serde(deserialize_with = "Option::deserialize")]
    value: Option<OptionValue>,
}

async fn user_list(State(web): State<Web>, bearer: Bearer) -> ApiResult<Json<Vec<Own>>> {
    scope::require(&bearer, Op::UserSettingsRead)?;
    let list = web.core.user_settings(&bearer.actor, None).await?;
    Ok(Json(list.into_iter().map(|v| Own { key: v.key, value: v.value, own: v.own }).collect()))
}

async fn user_one(State(web): State<Web>, bearer: Bearer, Path(key): Path<String>) -> ApiResult<Json<Shown>> {
    scope::require(&bearer, Op::UserSettingsRead)?;
    let value = web.core.user_setting(&bearer.actor, None, &key).await?;
    Ok(Json(Shown { key, value }))
}

async fn user_put(
    State(web): State<Web>,
    bearer: Bearer,
    Path(key): Path<String>,
    Json(body): Json<ValueBody>,
) -> ApiResult<StatusCode> {
    scope::require(&bearer, Op::UserSettingsWrite)?;
    web.core.set_user_setting(&bearer.actor, None, &key, body.value).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn bot_list(State(web): State<Web>, bearer: Bearer) -> ApiResult<Json<Vec<Shown>>> {
    scope::require(&bearer, Op::BotSettingsRead)?;
    let list = web.core.bot_settings(&bearer.actor, None).await?;
    Ok(Json(list.into_iter().map(|(key, value)| Shown { key, value: Some(value) }).collect()))
}

async fn bot_one(State(web): State<Web>, bearer: Bearer, Path(key): Path<String>) -> ApiResult<Json<Shown>> {
    scope::require(&bearer, Op::BotSettingsRead)?;
    let value = web.core.bot_setting(&bearer.actor, None, &key).await?;
    Ok(Json(Shown { key, value }))
}

async fn bot_put(
    State(web): State<Web>,
    bearer: Bearer,
    Path(key): Path<String>,
    Json(body): Json<ValueBody>,
) -> ApiResult<StatusCode> {
    scope::require(&bearer, Op::BotSettingsWrite)?;
    web.core.set_bot_setting(&bearer.actor, None, &key, body.value).await?;
    Ok(StatusCode::NO_CONTENT)
}
