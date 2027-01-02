//! Tests the MCP transport's guards, and which tools each token scope may run, including card confirmation.

use std::net::SocketAddr;

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{HeaderMap, Request, StatusCode, header};
use http_body_util::BodyExt;
use rmlx_types::{Actor, Answer, Event, Surface, TokenScope};
use serde_json::{Value, json};
use tower::ServiceExt;

use crate::api::testing::{harness, token};
use crate::http::{Live, layers_limits, limits::Limits};
use crate::testing::{Harness, OWNER};

fn modern(method: &str, name: Option<&str>, params: Value) -> (Vec<(&'static str, String)>, String) {
    let mut params = params;
    params["_meta"] = json!({
        "io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientCapabilities": {},
    });
    let mut headers = vec![("mcp-protocol-version", "2026-07-28".to_owned()), ("mcp-method", method.to_owned())];
    if let Some(name) = name {
        headers.push(("mcp-name", name.to_owned()));
    }
    (headers, json!({ "jsonrpc": "2.0", "id": 7, "method": method, "params": params }).to_string())
}

async fn send(
    h: &Harness,
    method: &str,
    headers: &[(&'static str, String)],
    body: String,
) -> (StatusCode, HeaderMap, Value) {
    let mut builder = Request::builder().method(method).uri("/mcp").header(header::CONTENT_TYPE, "application/json");
    for (name, value) in headers {
        builder = builder.header(*name, value);
    }
    let response = h.send(builder.body(Body::from(body)).unwrap()).await;
    let (status, headers) = (response.status(), response.headers().clone());
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, headers, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

fn bearer(token: &str) -> (&'static str, String) {
    ("authorization", format!("Bearer {token}"))
}

#[tokio::test]
async fn transport() {
    let off = harness("").await;
    let owner = off.actor(OWNER, Surface::Web).await;
    let admin = token(&off, &owner, TokenScope::Admin).await;
    let (headers, body) = modern("tools/list", None, json!({}));
    for method in ["POST", "GET"] {
        let (status, ..) = send(&off, method, &[headers.clone(), vec![bearer(&admin)]].concat(), body.clone()).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{method} while off");
    }

    let h = harness("ENABLE_MCP = true").await;
    let owner = h.actor(OWNER, Surface::Web).await;
    let admin = token(&h, &owner, TokenScope::Admin).await;
    let auth = vec![bearer(&admin)];
    assert_eq!(send(&h, "GET", &auth, String::new()).await.0, StatusCode::METHOD_NOT_ALLOWED);

    let session = h.web.core.open_session(owner.user, "test").await.unwrap();
    let cookie = ("cookie", format!("{}={}", crate::auth::session::COOKIE, session.cookie));
    assert_eq!(
        send(&h, "POST", &[headers.clone(), vec![cookie]].concat(), body.clone()).await.0,
        StatusCode::UNAUTHORIZED
    );

    let foreign = [headers.clone(), auth.clone(), vec![("origin", "https://evil.example".to_owned())]].concat();
    assert_eq!(send(&h, "POST", &foreign, body.clone()).await.0, StatusCode::FORBIDDEN);

    let (mut headers, body) = modern("tools/call", Some("list_tasks"), json!({ "name": "submit", "arguments": {} }));
    headers.extend(auth.clone());
    let (status, _, reply) = send(&h, "POST", &headers, body).await;
    assert_eq!((status, &reply["error"]["code"], &reply["id"]), (StatusCode::BAD_REQUEST, &json!(-32020), &json!(7)));

    let initialize = json!({
        "jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": { "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "c", "version": "1" } },
    });
    let (status, headers, reply) = send(&h, "POST", &auth, initialize.to_string()).await;
    assert_eq!((status, &reply["result"]["protocolVersion"]), (StatusCode::OK, &json!("2025-11-25")));
    assert!(!headers.contains_key("mcp-session-id"));

    let huge = format!("{{\"pad\":\"{}\"}}", "a".repeat(1024 * 1024));
    assert_eq!(send(&h, "POST", &auth, huge).await.0, StatusCode::PAYLOAD_TOO_LARGE);

    let limited = layers_limits(
        super::routes().with_state(h.web.clone()),
        Live::of(&h.web),
        Limits { token: 1, ..Limits::default() },
    );
    let (headers, body) = modern("ping", None, json!({}));
    let mut statuses = Vec::new();
    for _ in 0..2 {
        let mut builder = Request::builder().method("POST").uri("/mcp");
        for (name, value) in headers.iter().chain(&auth) {
            builder = builder.header(*name, value);
        }
        let mut request = builder.body(Body::from(body.clone())).unwrap();
        request.extensions_mut().insert(ConnectInfo(SocketAddr::from(([198, 51, 100, 9], 443))));
        statuses.push(limited.clone().oneshot(request).await.unwrap().status());
    }
    assert_eq!(statuses, [StatusCode::OK, StatusCode::TOO_MANY_REQUESTS]);
}

async fn tool(h: &Harness, token: &str, name: &str, arguments: Value) -> (StatusCode, String) {
    let (mut headers, body) = modern("tools/call", Some(name), json!({ "name": name, "arguments": arguments }));
    headers.push(bearer(token));
    let (status, _, reply) = send(h, "POST", &headers, body).await;
    assert_eq!(reply["result"]["isError"], json!(true), "{reply}");
    (status, reply["result"]["content"][0]["text"].as_str().unwrap_or_default().to_owned())
}

#[tokio::test]
async fn tools_by_scope_and_card() {
    let h = harness("ENABLE_MCP = true").await;
    let owner = h.actor(OWNER, Surface::Web).await;
    let (read, tasks) = (token(&h, &owner, TokenScope::Read).await, token(&h, &owner, TokenScope::Tasks).await);

    let (mut headers, body) = modern("tools/list", None, json!({}));
    headers.push(bearer(&read));
    let (_, _, reply) = send(&h, "POST", &headers, body).await;
    let names: Vec<&str> =
        reply["result"]["tools"].as_array().unwrap().iter().filter_map(|t| t["name"].as_str()).collect();
    assert!(names.contains(&"list_tasks") && !names.contains(&"submit"), "{names:?}");

    let submit = json!({ "link": "https://example.com/a.bin", "args": "" });
    let scope = |needs: &str| (StatusCode::OK, json!({ "error": "web_api.scope", "scope": needs }).to_string());
    assert_eq!(tool(&h, &read, "submit", submit.clone()).await, scope("tasks"));
    assert_eq!(tool(&h, &read, "list_tasks", json!({ "all": true })).await, scope("admin"));

    let mut events = h.web.core.events();
    let decline = async {
        loop {
            if let Event::UserPrompt { user, chat: None, id, .. } = &*events.recv().await.unwrap() {
                let me = Actor { user: *user, surface: Surface::Telegram };
                h.web.core.answer(&me, None, *id, Answer::Confirmed(false)).await.unwrap();
                return;
            }
        }
    };
    let (got, ()) = tokio::join!(tool(&h, &tasks, "submit", submit), decline);
    assert_eq!(got.1, json!({ "error": "ai.declined" }).to_string());
    assert!(h.web.core.list(&owner, None, true).await.unwrap().is_empty());

    let (_, text) = tool(&h, &read, "get_user_setting", json!({ "key": "S3CRET_MARKER" })).await;
    assert!(text.starts_with(r#"{"error":""#) && !text.contains("S3CRET_MARKER"), "{text}");
}
