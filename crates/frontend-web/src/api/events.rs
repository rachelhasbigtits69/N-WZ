//! `/api/v1/events`, task events over WebSocket. `upgrade`: checks origin and cookie before upgrading; `first_token`:
//! a token arrives in the first message, never the URL; `alive`: rechecks revocation and access; `message`: prompts
//! only to those who may answer; `task_event`: event JSON without links or paths, of
//! other people's tasks only with the admin scope; `origin_ok`: own or `CORS_ORIGINS`
//! origin.

use std::collections::HashSet;
use std::time::Duration;

use axum::Router;
use axum::extract::State;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::Response;
use futures_util::stream::SplitSink;
use futures_util::{SinkExt, StreamExt};
use rmlx_types::{Actor, Event, PromptId, TaskId, TokenScope};
use serde_json::{Value, json};
use tokio::sync::broadcast::error::RecvError;

use super::scope::{self, Op};
use super::{ApiError, ApiResult};
use crate::auth::session;
use crate::http::Live;
use crate::http::cors;
use crate::pages::panel::say;
use crate::state::Web;

#[cfg(test)]
mod tests;

const FIRST: Duration = Duration::from_secs(5);
const SEND: Duration = Duration::from_secs(10);
#[cfg(not(test))]
const RECHECK: Duration = Duration::from_secs(15);
#[cfg(test)]
const RECHECK: Duration = Duration::from_millis(100);

pub fn routes() -> Router<Web> {
    Router::new().route("/events", axum::routing::get(upgrade))
}

enum Auth {
    Session { cookie: String, actor: Actor },
    Message,
}

struct Caller {
    actor: Actor,
    scope: TokenScope,
    check: Check,
}

enum Check {
    Token(String),
    Cookie(String),
}

async fn upgrade(State(web): State<Web>, ws: WebSocketUpgrade, headers: HeaderMap) -> ApiResult<Response> {
    let origin = headers.get(header::ORIGIN).and_then(|value| value.to_str().ok());
    if origin.is_some_and(|origin| !origin_ok(&web, &headers, origin)) {
        return Err(ApiError(StatusCode::FORBIDDEN, "web_api.origin".to_owned()));
    }
    let auth = match session::cookie(&headers) {
        Some(cookie) => {
            if origin.is_none() {
                return Err(ApiError(StatusCode::FORBIDDEN, "web_api.origin".to_owned()));
            }
            let viewer = session::viewer(cookie, &web)
                .await
                .map_err(|status| ApiError(status, "web_auth.no_session".to_owned()))?;
            Auth::Session { cookie: cookie.to_owned(), actor: viewer.actor }
        }
        None => Auth::Message,
    };
    Ok(ws.max_message_size(4096).max_frame_size(4096).on_upgrade(move |socket| run(web, socket, auth)))
}

pub(crate) fn origin_ok(web: &Web, headers: &HeaderMap, origin: &str) -> bool {
    let origin = origin.to_ascii_lowercase();
    own(web, headers, &origin)
        || Live::of(web).strings("CORS_ORIGINS").iter().any(|entry| cors::allowed(entry, &origin))
}

fn own(web: &Web, headers: &HeaderMap, origin: &str) -> bool {
    match web.core.base_url() {
        Some(base) => base.to_ascii_lowercase().split_once("://").is_some_and(|(scheme, rest)| {
            origin == format!("{}://{}", scheme, rest.split('/').next().unwrap_or_default())
        }),
        None => origin.split_once("://").is_some_and(|(_, authority)| {
            headers
                .get(header::HOST)
                .and_then(|host| host.to_str().ok())
                .is_some_and(|host| authority == host.to_ascii_lowercase())
        }),
    }
}

async fn run(web: Web, mut socket: WebSocket, auth: Auth) {
    let mut events = web.core.events();
    let caller = match auth {
        Auth::Session { cookie, actor } => Caller { actor, scope: TokenScope::Admin, check: Check::Cookie(cookie) },
        Auth::Message => match first_token(&web, &mut socket).await {
            Some((token, actor, scope)) if scope::allows(scope, Op::Events) => {
                Caller { actor, scope, check: Check::Token(token) }
            }
            _ => {
                let _ = socket.send(Message::Close(None)).await;
                return;
            }
        },
    };
    if !permitted(&web, &caller.actor).await || socket.send(text(json!({ "type": "ready" }))).await.is_err() {
        return;
    }
    let (mut sink, mut stream) = socket.split();
    let mut prompts = HashSet::new();
    let mut recheck = tokio::time::interval(RECHECK);
    loop {
        tokio::select! {
            frame = stream.next() => match frame {
                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                _ => {}
            },
            received = events.recv() => match received {
                Ok(event) => {
                    if let Some(out) = message(&web, &caller, &mut prompts, &event).await
                        && !send(&mut sink, out).await
                    {
                        break;
                    }
                }
                Err(RecvError::Lagged(missed)) => {
                    if !send(&mut sink, text(json!({ "type": "lagged", "missed": missed }))).await {
                        break;
                    }
                }
                Err(RecvError::Closed) => break,
            },
            _ = recheck.tick() => {
                if !alive(&web, &caller).await {
                    send(&mut sink, Message::Close(None)).await;
                    break;
                }
            }
        }
    }
}

async fn first_token(web: &Web, socket: &mut WebSocket) -> Option<(String, Actor, TokenScope)> {
    let Ok(Some(Ok(Message::Text(text)))) = tokio::time::timeout(FIRST, socket.recv()).await else {
        return None;
    };
    let token = serde_json::from_str::<Value>(&text).ok()?.get("token")?.as_str()?.to_owned();
    if !token.starts_with("rmlx_") || token.len() > 128 {
        return None;
    }
    let (actor, scope) = web.core.bearer(&token).await.ok().flatten()?;
    Some((token, actor, scope))
}

async fn alive(web: &Web, caller: &Caller) -> bool {
    let checked = match &caller.check {
        Check::Token(token) => web.core.bearer(token).await.map(|found| found.is_some()),
        Check::Cookie(cookie) => web.core.session(cookie).await.map(|found| found.is_some()),
    };
    checked.unwrap_or(false) && permitted(web, &caller.actor).await
}

async fn permitted(web: &Web, actor: &Actor) -> bool {
    web.core.list(actor, None, false).await.is_ok()
}

async fn message(web: &Web, caller: &Caller, prompts: &mut HashSet<PromptId>, event: &Event) -> Option<Message> {
    match event {
        Event::TaskAdded(id) => task_event(web, caller, "added", *id, None, false).await,
        Event::TaskChanged(id) => task_event(web, caller, "changed", *id, None, false).await,
        Event::TaskDone { task: id, .. } => task_event(web, caller, "done", *id, None, true).await,
        Event::TaskCancelled(id) => task_event(web, caller, "cancelled", *id, None, true).await,
        Event::TaskFailed { task: id, key, args, .. } => {
            let mine = web.core.ended(*id).is_some_and(|t| t.owner == caller.actor.user);
            let args: Vec<_> = args.iter().map(|(name, value)| (name.as_str(), value.as_str())).collect();
            task_event(web, caller, "failed", *id, Some((key, mine.then(|| say(key, &args)))), true).await
        }
        Event::Prompt { task, id, prompt } => {
            let others = web.core.task(*task).is_none_or(|t| t.owner != caller.actor.user);
            if !scope::allows(caller.scope, Op::PromptEvents)
                || (others && !scope::allows(caller.scope, Op::OthersTasks))
                || web.core.prompt(&caller.actor, None, *id).await.is_err()
            {
                return None;
            }
            prompts.insert(*id);
            Some(text(json!({ "type": "prompt", "id": id.0, "task": task.0, "prompt": prompt })))
        }
        Event::PromptEnded { task, id } => {
            prompts.remove(id).then(|| text(json!({ "type": "prompt_ended", "id": id.0, "task": task.0 })))
        }
        _ => None,
    }
}

async fn task_event(
    web: &Web,
    caller: &Caller,
    event: &str,
    id: TaskId,
    error: Option<(&str, Option<String>)>,
    ended_too: bool,
) -> Option<Message> {
    let info = web.core.task(id).or_else(|| ended_too.then(|| web.core.ended(id)).flatten())?;
    if info.owner != caller.actor.user && !scope::allows(caller.scope, Op::ListAllTasks) {
        return None;
    }
    let mut body = json!({ "type": "task", "event": event, "task": info.json() });
    if let Some((key, reason)) = error {
        body["error"] = json!(key);
        if let Some(reason) = reason {
            body["reason"] = json!(reason);
        }
    }
    Some(text(body))
}

async fn send(sink: &mut SplitSink<WebSocket, Message>, message: Message) -> bool {
    tokio::time::timeout(SEND, sink.send(message)).await.is_ok_and(|sent| sent.is_ok())
}

fn text(value: Value) -> Message {
    Message::Text(value.to_string().into())
}
