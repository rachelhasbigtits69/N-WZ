//! The panel's Drive and rclone routes. `sites`, `search`: torrent site search; `browse`: folders; `find`: searches
//! them by name; `count`, `delete`: a pasted link or listed id; `Target::item` refuses a whole drive or remote.

use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use rmlx_engine::args::link;
use rmlx_types::{EntryKind, Query, QueryMode, RemoteQuery, RemoteRef, SearchKind, Source};
use serde::Deserialize;
use serde_json::json;

use super::{Answer, Proven, done, failed, said, sent};
use crate::auth::Viewer;
use crate::state::Web;

pub fn routes() -> Router<Web> {
    Router::new()
        .route("/panel/search/sites", get(sites))
        .route("/panel/search", post(search))
        .route("/panel/cloud/browse", post(browse))
        .route("/panel/cloud/find", post(find))
        .route("/panel/cloud/count", post(count))
        .route("/panel/cloud/delete", post(delete))
}

async fn sites(State(web): State<Web>, viewer: Viewer) -> Answer {
    Ok(sent(web.core.search_sites(&viewer.actor, None, SearchKind::Torrent).await.map_err(failed)?))
}

#[derive(Deserialize)]
struct Search {
    #[serde(default)]
    text: String,
    provider: Option<String>,
    site: Option<String>,
    #[serde(default)]
    mode: QueryMode,
}

async fn search(State(web): State<Web>, caller: Proven, Json(body): Json<Search>) -> Answer {
    if body.mode == QueryMode::Search && body.text.trim().is_empty() {
        return Err(said(StatusCode::BAD_REQUEST, "Type what to search for."));
    }
    let query = Query {
        text: body.text.trim().to_owned(),
        kind: SearchKind::Torrent,
        site: body.site.filter(|site| !site.is_empty()),
        limit: 0,
        mode: body.mode,
    };
    let provider = body.provider.filter(|provider| !provider.is_empty());
    Ok(sent(web.core.search(&caller.actor, None, provider.as_deref(), query).await.map_err(failed)?))
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Place {
    Drive,
    Rclone,
}

#[derive(Deserialize)]
struct Target {
    place: Place,
    #[serde(default)]
    at: String,
}

impl Target {
    fn remote(self) -> RemoteRef {
        match self.place {
            Place::Drive => RemoteRef::Drive(self.at),
            Place::Rclone => RemoteRef::Rclone(self.at),
        }
    }

    fn item(self) -> Result<RemoteRef, axum::response::Response> {
        let at = self.at.trim();
        let whole = match self.place {
            Place::Drive => at.is_empty() || at.ends_with(':'),
            Place::Rclone => at
                .strip_prefix("mrcc:")
                .unwrap_or(at)
                .split_once(':')
                .is_none_or(|(_, path)| path.trim_matches('/').is_empty()),
        };
        if whole { Err(said(StatusCode::BAD_REQUEST, "Choose a file or a folder.")) } else { Ok(self.remote()) }
    }
}

async fn browse(State(web): State<Web>, caller: Proven, Json(body): Json<Target>) -> Answer {
    Ok(sent(web.core.remote_browse(&caller.actor, None, body.remote(), EntryKind::Both).await.map_err(failed)?))
}

#[derive(Deserialize)]
struct Find {
    text: String,
    #[serde(default)]
    drive: String,
}

async fn find(State(web): State<Web>, caller: Proven, Json(body): Json<Find>) -> Answer {
    if body.text.trim().is_empty() {
        return Err(said(StatusCode::BAD_REQUEST, "Type what to search for."));
    }
    let query =
        RemoteQuery { text: body.text.trim().to_owned(), kind: EntryKind::Both, recursive: true, drive: body.drive };
    Ok(sent(web.core.remote_search(&caller.actor, None, query).await.map_err(failed)?))
}

#[derive(Deserialize)]
struct Pasted {
    link: Option<String>,
    #[serde(flatten)]
    target: Option<Target>,
}

impl Pasted {
    fn item(self) -> Result<RemoteRef, axum::response::Response> {
        match (self.link.as_deref().map(str::trim).and_then(link::classify), self.target) {
            (Some(Source::GDriveId(id)), _) => Ok(RemoteRef::Drive(id)),
            (Some(Source::RclonePath(at)), _) => Target { place: Place::Rclone, at }.item(),
            (None, Some(target)) => target.item(),
            _ => Err(said(StatusCode::BAD_REQUEST, "That isn't a Drive link or an rclone path.")),
        }
    }
}

async fn count(State(web): State<Web>, caller: Proven, Json(body): Json<Pasted>) -> Answer {
    let counted = web.core.remote_count(&caller.actor, None, body.item()?).await.map_err(failed)?;
    Ok(sent(json!({
        "name": counted.name, "size": counted.size, "files": counted.files, "folders": counted.folders,
    })))
}

async fn delete(State(web): State<Web>, caller: Proven, Json(body): Json<Pasted>) -> Answer {
    web.core.remote_delete(&caller.actor, None, body.item()?).await.map_err(failed)?;
    Ok(done())
}
