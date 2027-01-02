//! The panel's user routes. `list`: known users; `change`: authorize, website, sudo, blacklist and their opposites, checking
//! the role before creating a user record.

use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use rmlx_engine::core::users::Blacklist;
use rmlx_types::ChatRef;
use serde::Deserialize;
use serde_json::json;

use super::{Answer, Proven, done, failed, said, sent};
use crate::auth::Viewer;
use crate::state::Web;

pub fn routes() -> Router<Web> {
    Router::new().route("/panel/users", get(list).post(change))
}

async fn list(State(web): State<Web>, viewer: Viewer) -> Answer {
    let all = web.core.users(&viewer.actor, None).await.map_err(failed)?;
    let users: Vec<_> = all
        .users
        .iter()
        .map(|u| {
            let blocked = u.blacklist.as_ref().map(|b| match b {
                Blacklist::Forever => json!(true),
                Blacklist::Until(at) => json!(at),
            });
            json!({ "id": u.id.0, "telegram": u.telegram, "role": u.role, "blocked": blocked, "web": u.web })
        })
        .collect();
    Ok(sent(json!({ "users": users, "chats": all.chats })))
}

#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "snake_case")]
enum Action {
    Allow,
    Disallow,
    AllowWeb,
    DisallowWeb,
    AddSudo,
    RemoveSudo,
    Block,
    Unblock,
}

#[derive(Deserialize)]
struct Change {
    action: Action,
    telegram: i64,
    thread: Option<i64>,
    minutes: Option<u64>,
}

async fn change(State(web): State<Web>, caller: Proven, Json(body): Json<Change>) -> Answer {
    let (core, actor) = (&web.core, &caller.actor);
    if body.telegram == 0 {
        return Err(said(StatusCode::BAD_REQUEST, "That isn't a Telegram id."));
    }
    if body.telegram < 0 {
        let chat = ChatRef { chat: body.telegram, thread: body.thread };
        match body.action {
            Action::Allow => core.authorize_chat(actor, None, chat).await,
            Action::Disallow => core.unauthorize_chat(actor, None, chat).await,
            _ => return Err(said(StatusCode::BAD_REQUEST, "That works for a person, not a group.")),
        }
        .map_err(failed)?;
        return Ok(done());
    }
    core.users(actor, None).await.map_err(failed)?;
    let user = core.identify(body.telegram).await.map_err(failed)?;
    match body.action {
        Action::Allow => core.authorize_user(actor, None, user).await,
        Action::Disallow => core.unauthorize_user(actor, None, user).await,
        Action::AllowWeb => core.set_web(actor, None, user, true).await,
        Action::DisallowWeb => core.set_web(actor, None, user, false).await,
        Action::AddSudo => core.add_sudo(actor, None, user).await,
        Action::RemoveSudo => core.remove_sudo(actor, None, user).await,
        Action::Block => core.blacklist(actor, None, user, body.minutes).await,
        Action::Unblock => core.unblacklist(actor, None, user).await,
    }
    .map_err(failed)?;
    Ok(done())
}
