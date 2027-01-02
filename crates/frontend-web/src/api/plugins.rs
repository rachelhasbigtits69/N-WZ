//! `/api/v1/plugins`: plugin management over the API. Handlers to list, browse the marketplace, install, show the
//! approval card, approve, enable, disable, update, uninstall and edit settings. It runs no plugin command and accepts
//! no uploaded archive.

use axum::Json;
use axum::Router;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{delete, get, post, put};
use rmlx_types::{ApprovalCard, InstallFrom, InstalledPlugin, Marketplace, PluginSetting};
use serde::Deserialize;

use super::ApiResult;
use super::scope::{self, Op};
use crate::auth::Bearer;
use crate::state::Web;

pub fn routes() -> Router<Web> {
    Router::new()
        .route("/plugins", get(list).post(install))
        .route("/plugins/marketplace", get(marketplace))
        .route("/plugins/{name}", delete(uninstall))
        .route("/plugins/{name}/card", get(card))
        .route("/plugins/{name}/approve", post(approve))
        .route("/plugins/{name}/enable", post(enable))
        .route("/plugins/{name}/disable", post(disable))
        .route("/plugins/{name}/update", post(update))
        .route("/plugins/{name}/settings", get(settings))
        .route("/plugins/{name}/settings/{key}", put(set_setting))
}

#[derive(Debug, Deserialize)]
struct Refresh {
    refresh: Option<bool>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct InstallBody {
    from: Origin,
    source: String,
    pick: Option<String>,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Origin {
    Github,
    Url,
    Market,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct TextBody {
    #[serde(deserialize_with = "Option::deserialize")]
    value: Option<String>,
}

async fn list(State(web): State<Web>, bearer: Bearer) -> ApiResult<Json<Vec<InstalledPlugin>>> {
    scope::require(&bearer, Op::Plugins)?;
    Ok(Json(web.core.plugins_list(&bearer.actor, None).await?))
}

async fn marketplace(
    State(web): State<Web>,
    bearer: Bearer,
    Query(refresh): Query<Refresh>,
) -> ApiResult<Json<Marketplace>> {
    scope::require(&bearer, Op::Plugins)?;
    Ok(Json(web.core.plugins_marketplace(&bearer.actor, None, refresh.refresh.unwrap_or(false)).await?))
}

async fn install(
    State(web): State<Web>,
    bearer: Bearer,
    Json(body): Json<InstallBody>,
) -> ApiResult<(StatusCode, Json<ApprovalCard>)> {
    scope::require(&bearer, Op::Plugins)?;
    let from = match body.from {
        Origin::Github => InstallFrom::Github(body.source),
        Origin::Url => InstallFrom::Url(body.source),
        Origin::Market => InstallFrom::Market(body.source),
    };
    let card = web.core.plugins_install(&bearer.actor, None, from, body.pick).await?;
    Ok((StatusCode::CREATED, Json(card)))
}

async fn card(State(web): State<Web>, bearer: Bearer, Path(name): Path<String>) -> ApiResult<Json<ApprovalCard>> {
    scope::require(&bearer, Op::Plugins)?;
    Ok(Json(web.core.plugins_card(&bearer.actor, None, &name).await?))
}

async fn approve(State(web): State<Web>, bearer: Bearer, Path(name): Path<String>) -> ApiResult<StatusCode> {
    scope::require(&bearer, Op::Plugins)?;
    web.core.plugins_approve(&bearer.actor, None, &name).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn enable(State(web): State<Web>, bearer: Bearer, Path(name): Path<String>) -> ApiResult<StatusCode> {
    scope::require(&bearer, Op::Plugins)?;
    web.core.plugins_enable(&bearer.actor, None, &name).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn disable(State(web): State<Web>, bearer: Bearer, Path(name): Path<String>) -> ApiResult<StatusCode> {
    scope::require(&bearer, Op::Plugins)?;
    web.core.plugins_disable(&bearer.actor, None, &name).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn update(State(web): State<Web>, bearer: Bearer, Path(name): Path<String>) -> ApiResult<Json<ApprovalCard>> {
    scope::require(&bearer, Op::Plugins)?;
    Ok(Json(web.core.plugins_update(&bearer.actor, None, &name).await?))
}

async fn uninstall(State(web): State<Web>, bearer: Bearer, Path(name): Path<String>) -> ApiResult<StatusCode> {
    scope::require(&bearer, Op::Plugins)?;
    web.core.plugins_uninstall(&bearer.actor, None, &name).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn settings(
    State(web): State<Web>,
    bearer: Bearer,
    Path(name): Path<String>,
) -> ApiResult<Json<Vec<PluginSetting>>> {
    scope::require(&bearer, Op::Plugins)?;
    Ok(Json(web.core.plugins_settings(&bearer.actor, None, &name).await?))
}

async fn set_setting(
    State(web): State<Web>,
    bearer: Bearer,
    Path((name, key)): Path<(String, String)>,
    Json(body): Json<TextBody>,
) -> ApiResult<StatusCode> {
    scope::require(&bearer, Op::Plugins)?;
    web.core.plugins_set_setting(&bearer.actor, None, &name, &key, body.value).await?;
    Ok(StatusCode::NO_CONTENT)
}
