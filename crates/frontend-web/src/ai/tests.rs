//! Tests the AI box's CSRF token, turn ownership, `AI_ENABLED` and that only its own session answers a card.

use std::sync::Arc;

use async_trait::async_trait;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use axum::response::Response;
use http_body_util::BodyExt;
use rmlx_engine::core::Core;
use rmlx_types::{Actor, Ask, Assistant, Failure, OptionValue, Origin, Prompt, Reply, Surface, TokenScope};
use serde_json::Value;

use crate::auth::{csrf, session};
use crate::testing::{Harness, OWNER};

struct Fake;

#[async_trait]
impl Assistant for Fake {
    async fn ask(&self, _: &Actor, _: &Origin, _: Ask) -> Reply {
        Reply { text: "<b>hi</b> &lt;script&gt;".into(), ..Reply::default() }
    }

    async fn explain(&self, _: &Actor, _: &Origin, _: Failure) -> Reply {
        Reply::default()
    }
}

async fn open(h: &Harness, telegram: i64) -> (String, String) {
    let actor = h.actor(telegram, Surface::Web).await;
    let session = h.web.core.open_session(actor.user, "test").await.unwrap();
    (format!("{}={}", session::COOKIE, session.cookie), session.csrf)
}

async fn json(response: Response) -> Value {
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&bytes).unwrap()
}

#[tokio::test]
async fn the_box_needs_csrf_your_own_turn_and_ai_enabled() {
    let mut h = Harness::new("AI_PROVIDER = \"claude\"").await;
    h.web.assistant = Some(Arc::new(Fake));
    let owner = h.actor(OWNER, Surface::Web).await;
    h.web.core.set_user_setting(&owner, None, "AI_ENABLED", Some(OptionValue::Bool(true))).await.unwrap();
    let (cookie, token) = open(&h, OWNER).await;

    let turn = |token: Option<&str>| {
        let mut builder = Request::post("/ai/turn")
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::COOKIE, cookie.clone());
        if let Some(token) = token {
            builder = builder.header(csrf::HEADER, token);
        }
        builder.body(Body::from(r#"{"text":"hello"}"#)).unwrap()
    };
    assert_eq!(h.send(turn(None)).await.status(), StatusCode::FORBIDDEN, "no CSRF token");

    let response = h.send(turn(Some(&token))).await;
    assert_eq!(response.status(), StatusCode::CREATED);
    let id = json(response).await["id"].as_u64().unwrap();

    let poll = Request::get(format!("/ai/turn/{id}")).header(header::COOKIE, cookie).body(Body::empty()).unwrap();
    let reply = json(h.send(poll).await).await;
    assert_eq!(
        (reply["status"].as_str(), reply["text"].as_str()),
        (Some("done"), Some("hi <script>")),
        "the markup is stripped and unescaped: {reply}"
    );

    let other = h.actor(103, Surface::Web).await;
    h.web.core.set_web(&owner, None, other.user, true).await.unwrap();
    h.web.core.set_user_setting(&other, None, "AI_ENABLED", Some(OptionValue::Bool(true))).await.unwrap();
    let (other_cookie, _) = open(&h, 103).await;
    let poll = Request::get(format!("/ai/turn/{id}")).header(header::COOKIE, other_cookie).body(Body::empty()).unwrap();
    assert_eq!(h.send(poll).await.status(), StatusCode::NOT_FOUND, "another user's turn id");

    let off = h.actor(104, Surface::Web).await;
    h.web.core.set_web(&owner, None, off.user, true).await.unwrap();

    let (off_cookie, _) = open(&h, 104).await;
    let page = Request::get("/ai").header(header::COOKIE, off_cookie).body(Body::empty()).unwrap();
    assert_eq!(h.send(page).await.status(), StatusCode::NOT_FOUND, "AI_ENABLED off");
}

struct Carding(Arc<Core>);

#[async_trait]
impl Assistant for Carding {
    async fn ask(&self, actor: &Actor, _: &Origin, _: Ask) -> Reply {
        let card = Prompt::Confirm { key: "ai.card_submit".into(), diff: Some("/mirror https://x.test/a -z".into()) };
        let text = if matches!(self.0.confirm(actor, None, card).await, Ok(true)) { "started" } else { "declined" };
        Reply { text: text.into(), ..Reply::default() }
    }

    async fn explain(&self, _: &Actor, _: &Origin, _: Failure) -> Reply {
        Reply::default()
    }
}

#[tokio::test]
async fn a_card_is_answered_only_by_its_own_session() {
    let mut h = Harness::new("AI_PROVIDER = \"claude\"").await;
    h.web.assistant = Some(Arc::new(Carding(Arc::clone(&h.web.core))));
    let owner = h.actor(OWNER, Surface::Web).await;
    let other = h.actor(103, Surface::Web).await;
    h.web.core.set_web(&owner, None, other.user, true).await.unwrap();
    for actor in [&owner, &other] {
        h.web.core.set_user_setting(actor, None, "AI_ENABLED", Some(OptionValue::Bool(true))).await.unwrap();
    }
    let (cookie, token) = open(&h, OWNER).await;
    let (other_cookie, other_token) = open(&h, 103).await;
    let bearer = h.web.core.create_token(&owner, TokenScope::Admin, "t", None).await.unwrap().token;

    let post = |uri: String, headers: &[(&str, &str)], body: &str| {
        let mut builder = Request::post(uri).header(header::CONTENT_TYPE, "application/json");
        for (name, value) in headers {
            builder = builder.header(*name, *value);
        }
        builder.body(Body::from(body.to_owned())).unwrap()
    };
    let started =
        h.send(post("/ai/turn".into(), &[("cookie", &cookie), (csrf::HEADER, &token)], r#"{"text":"go"}"#)).await;
    let turn = json(started).await["id"].as_u64().unwrap();
    let poll = |seen: &str| {
        Request::get(format!("/ai/turn/{turn}{seen}"))
            .header(header::COOKIE, cookie.clone())
            .body(Body::empty())
            .unwrap()
    };
    let card = json(h.send(poll("")).await).await;
    assert_eq!(card["status"], "confirm", "{card}");
    assert_eq!(
        (card["text"].as_str(), card["diff"].as_str()),
        (Some("Start this task?"), Some("/mirror https://x.test/a -z"))
    );
    let uri = format!("/ai/confirm/{}", card["id"]);
    let yes = r#"{"confirmed":true}"#;

    let by_token = h.send(post(uri.clone(), &[("authorization", &format!("Bearer {bearer}"))], yes)).await;
    assert_eq!(by_token.status(), StatusCode::UNAUTHORIZED, "a token never answers");
    let no_csrf = h.send(post(uri.clone(), &[("cookie", &cookie)], yes)).await;
    assert_eq!(no_csrf.status(), StatusCode::FORBIDDEN);
    let stranger = h.send(post(uri.clone(), &[("cookie", &other_cookie), (csrf::HEADER, &other_token)], yes)).await;
    assert_eq!(stranger.status(), StatusCode::NOT_FOUND, "another user's session");
    assert_eq!(json(h.send(poll("")).await).await["status"], "confirm", "the card still waits");

    let own = h.send(post(uri, &[("cookie", &cookie), (csrf::HEADER, &token)], yes)).await;
    assert_eq!(own.status(), StatusCode::NO_CONTENT);
    let done = json(h.send(poll(&format!("?seen={}", card["id"]))).await).await;
    assert_eq!((done["status"].as_str(), done["text"].as_str()), (Some("done"), Some("started")), "{done}");
}
