//! The panel's plugin routes. `list`, `market`: browse; `install`, `install_file`: fetch and show requested
//! permissions; `act`: approve, enable, disable, update or uninstall; `settings`, `set`: plugin settings.

use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use rmlx_types::InstallFrom;
use serde::Deserialize;

use super::{Answer, Proven, done, failed, sent};
use crate::auth::Viewer;
use crate::state::Web;

pub fn routes() -> Router<Web> {
    Router::new()
        .route("/panel/plugins", get(list).post(install))
        .route("/panel/plugins/file", post(install_file).layer(DefaultBodyLimit::max(16 * 1024 * 1024)))
        .route("/panel/plugins/market", get(market))
        .route("/panel/plugins/act", post(act))
        .route("/panel/plugins/{name}/settings", post(settings).put(set))
}

async fn list(State(web): State<Web>, viewer: Viewer) -> Answer {
    Ok(sent(web.core.plugins_list(&viewer.actor, None).await.map_err(failed)?))
}

async fn market(State(web): State<Web>, viewer: Viewer) -> Answer {
    Ok(sent(web.core.plugins_marketplace(&viewer.actor, None, false).await.map_err(failed)?))
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum From {
    Github,
    Url,
    Market,
}

#[derive(Deserialize)]
struct Install {
    from: From,
    source: String,
    pick: Option<String>,
}

async fn install(State(web): State<Web>, caller: Proven, Json(body): Json<Install>) -> Answer {
    let source = body.source.trim().to_owned();
    let from = match body.from {
        From::Github => InstallFrom::Github(source),
        From::Url => InstallFrom::Url(source),
        From::Market => InstallFrom::Market(source),
    };
    let pick = body.pick.filter(|pick| !pick.is_empty());
    Ok(sent(web.core.plugins_install(&caller.actor, None, from, pick).await.map_err(failed)?))
}

#[derive(Deserialize)]
struct Pick {
    pick: Option<String>,
}

async fn install_file(
    State(web): State<Web>,
    caller: Proven,
    Query(Pick { pick }): Query<Pick>,
    file: Bytes,
) -> Answer {
    let (from, pick) = (InstallFrom::Upload(file.to_vec()), pick.filter(|pick| !pick.is_empty()));
    Ok(sent(web.core.plugins_install(&caller.actor, None, from, pick).await.map_err(failed)?))
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Action {
    Card,
    Approve,
    Enable,
    Disable,
    Update,
    Uninstall,
}

#[derive(Deserialize)]
struct Act {
    name: String,
    action: Action,
}

async fn act(State(web): State<Web>, caller: Proven, Json(Act { name, action }): Json<Act>) -> Answer {
    let (core, actor) = (&web.core, &caller.actor);
    match action {
        Action::Card => return Ok(sent(core.plugins_card(actor, None, &name).await.map_err(failed)?)),
        Action::Update => return Ok(sent(core.plugins_update(actor, None, &name).await.map_err(failed)?)),
        Action::Approve => core.plugins_approve(actor, None, &name).await,
        Action::Enable => core.plugins_enable(actor, None, &name).await,
        Action::Disable => core.plugins_disable(actor, None, &name).await,
        Action::Uninstall => core.plugins_uninstall(actor, None, &name).await,
    }
    .map_err(failed)?;
    Ok(done())
}

async fn settings(State(web): State<Web>, caller: Proven, Path(name): Path<String>) -> Answer {
    Ok(sent(web.core.plugins_settings(&caller.actor, None, &name).await.map_err(failed)?))
}

#[derive(Deserialize)]
struct Set {
    key: String,
    #[serde(deserialize_with = "Option::deserialize")]
    value: Option<String>,
}

async fn set(State(web): State<Web>, caller: Proven, Path(name): Path<String>, Json(body): Json<Set>) -> Answer {
    web.core.plugins_set_setting(&caller.actor, None, &name, &body.key, body.value).await.map_err(failed)?;
    Ok(done())
}
