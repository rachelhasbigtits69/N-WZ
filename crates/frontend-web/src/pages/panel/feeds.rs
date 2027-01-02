//! The panel's RSS routes. `list`: the caller's feeds, or everyone's for sudo; `add`, `edit`: subscriptions; `change`:
//! pauses, resumes or removes; `items`: a feed's entries; `scheduler`: controls it.

use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use rmlx_engine::core::rss::line;
use rmlx_engine::core::rss::ops::{Change, Got, Subscribed};
use rmlx_types::Role;
use serde::Deserialize;
use serde_json::json;

use super::{Answer, Proven, done, failed, said, sent};
use crate::auth::Viewer;
use crate::state::Web;

pub fn routes() -> Router<Web> {
    Router::new()
        .route("/panel/feeds", get(list).post(add))
        .route("/panel/feeds/change", post(change))
        .route("/panel/feeds/edit", post(edit))
        .route("/panel/feeds/items", post(items))
        .route("/panel/feeds/scheduler", post(scheduler))
}

#[derive(Deserialize)]
struct Page {
    #[serde(default)]
    all: bool,
    #[serde(default)]
    start: usize,
}

async fn list(State(web): State<Web>, viewer: Viewer, Query(page): Query<Page>) -> Answer {
    let listing = web.core.rss_list(&viewer.actor, None, page.all, page.start).await.map_err(failed)?;
    let feeds: Vec<_> = listing
        .feeds
        .iter()
        .map(|f| {
            json!({
                "title": f.title, "last": f.last_title, "paused": f.paused, "command": f.command,
                "include": f.include, "exclude": f.exclude, "mine": f.user == viewer.actor.user,
            })
        })
        .collect();
    let menu = if web.core.has_role(&viewer.actor, None, Role::Sudo).await {
        web.core.rss_menu(&viewer.actor, None).await.ok().map(|m| json!({ "running": m.running, "chat": m.chat }))
    } else {
        None
    };
    Ok(sent(json!({ "feeds": feeds, "total": listing.total, "scheduler": menu })))
}

#[derive(Deserialize)]
struct Line {
    line: String,
}

async fn add(State(web): State<Web>, caller: Proven, Json(body): Json<Line>) -> Answer {
    let subs: Result<Vec<_>, _> = line::subscriptions(body.line.trim()).into_iter().collect();
    let Ok(subs) = subs else {
        return Err(said(StatusCode::BAD_REQUEST, "Give the feed a one-word title and a link."));
    };
    if subs.iter().any(|sub| !(sub.link.starts_with("http://") || sub.link.starts_with("https://"))) {
        return Err(said(StatusCode::BAD_REQUEST, "A feed's link starts with http:// or https://."));
    }
    let mut empty = false;
    for result in web.core.rss_subscribe(&caller.actor, None, None, subs).await.map_err(failed)? {
        match result {
            Subscribed::Added { latest, .. } => empty |= latest.is_none(),
            Subscribed::Taken(title) => {
                return Err(said(StatusCode::CONFLICT, &format!("You already have a feed called {title}.")));
            }
            Subscribed::Failed(_) => return Err(said(StatusCode::BAD_REQUEST, "That feed can't be read.")),
        }
    }
    Ok(sent(json!({ "empty": empty })))
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Action {
    Pause,
    Resume,
    Remove,
}

#[derive(Deserialize)]
struct Turn {
    title: String,
    action: Action,
}

async fn change(State(web): State<Web>, caller: Proven, Json(body): Json<Turn>) -> Answer {
    let change = match body.action {
        Action::Pause => Change::Pause,
        Action::Resume => Change::Resume,
        Action::Remove => Change::Unsubscribe,
    };
    let updated = web.core.rss_update(&caller.actor, None, &[body.title], change).await.map_err(failed)?;
    if updated.missing.is_empty() { Ok(done()) } else { Err(said(StatusCode::NOT_FOUND, "No such feed.")) }
}

async fn edit(State(web): State<Web>, caller: Proven, Json(body): Json<Line>) -> Answer {
    let edits: Result<Vec<_>, _> = line::edits(body.line.trim()).into_iter().collect();
    let Ok(edits) = edits else { return Err(said(StatusCode::BAD_REQUEST, "Those options can't be read.")) };
    let found = web.core.rss_edit(&caller.actor, None, edits).await.map_err(failed)?;
    if found.iter().all(|found| *found) { Ok(done()) } else { Err(said(StatusCode::NOT_FOUND, "No such feed.")) }
}

#[derive(Deserialize)]
struct Items {
    title: String,
}

async fn items(State(web): State<Web>, caller: Proven, Json(body): Json<Items>) -> Answer {
    for count in [10, 1] {
        match web.core.rss_get(&caller.actor, None, &body.title, count).await.map_err(failed)? {
            Got::Items(items) => {
                let items: Vec<_> =
                    items.iter().map(|i| json!({ "name": i.title, "link": i.link, "size": i.size })).collect();
                return Ok(sent(items));
            }
            Got::NoTitle => return Err(said(StatusCode::NOT_FOUND, "No such feed.")),
            Got::Failed(_) => return Err(said(StatusCode::BAD_REQUEST, "That feed can't be read.")),
            Got::Depth => {}
        }
    }
    Ok(sent(json!([])))
}

#[derive(Deserialize)]
struct Scheduler {
    on: bool,
}

async fn scheduler(State(web): State<Web>, caller: Proven, Json(body): Json<Scheduler>) -> Answer {
    web.core.rss_scheduler(&caller.actor, None, body.on).await.map_err(failed)?;
    Ok(done())
}
