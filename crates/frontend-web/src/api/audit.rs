//! `GET /api/v1/audit`. `log`: the newest audit entries, for the owner only, as the core checks.

use axum::Router;
use axum::extract::{Query, State};
use axum::response::IntoResponse;
use axum::routing::get;
use serde::Deserialize;

use super::ApiResult;
use super::scope::{self, Op};
use crate::auth::Bearer;
use crate::state::Web;

pub fn routes() -> Router<Web> {
    Router::new().route("/audit", get(log))
}

#[derive(Debug, Deserialize)]
struct Count {
    count: Option<usize>,
}

async fn log(State(web): State<Web>, bearer: Bearer, Query(count): Query<Count>) -> ApiResult<impl IntoResponse> {
    scope::require(&bearer, Op::Audit)?;
    let count = count.count.unwrap_or(50).clamp(1, 500);
    Ok(axum::Json(web.core.audit_log(&bearer.actor, None, count).await?))
}
