//! Tests the events socket over a real listener: origin checks, first-message tokens, prompt visibility and revoked
//! tokens.

use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use rmlx_types::{Actor, Destination, EngineHint, Origin, Source, TaskId, TaskOptions, TaskSpec, TokenScope};
use serde_json::{Value, json};
use tokio::net::{TcpListener, TcpStream};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async, tungstenite};
use tokio_util::sync::CancellationToken;

use crate::api::testing::{harness, token, user};
use crate::testing::{Harness, OWNER};

type Ws = WebSocketStream<MaybeTlsStream<TcpStream>>;

async fn serve(h: &Harness) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let live = crate::http::Live::of(&h.web);
    tokio::spawn(crate::http::serve(crate::router::router(h.web.clone()), live, listener, CancellationToken::new()));
    port
}

fn request(port: u16, query: &str, origin: Option<&str>, cookie: Option<&str>) -> tungstenite::http::Request<()> {
    let mut request = format!("ws://127.0.0.1:{port}/api/v1/events{query}").into_client_request().unwrap();
    for (name, value) in [("Origin", origin), ("Cookie", cookie)].into_iter().filter_map(|(n, v)| v.map(|v| (n, v))) {
        request.headers_mut().insert(name, HeaderValue::from_str(value).unwrap());
    }
    request
}

async fn refused(port: u16, origin: Option<&str>, cookie: Option<&str>) -> u16 {
    match connect_async(request(port, "", origin, cookie)).await {
        Err(tungstenite::Error::Http(response)) => response.status().as_u16(),
        Err(error) => panic!("the handshake failed oddly: {error}"),
        Ok(_) => panic!("the handshake wasn't refused"),
    }
}

async fn socket(port: u16, query: &str, origin: Option<&str>, cookie: Option<&str>) -> Ws {
    match connect_async(request(port, query, origin, cookie)).await {
        Ok((stream, _)) => stream,
        Err(tungstenite::Error::Http(response)) => panic!("the handshake was refused with {}", response.status()),
        Err(error) => panic!("the handshake failed: {error}"),
    }
}

async fn auth(ws: &mut Ws, token: &str) {
    ws.send(Message::text(json!({ "token": token }).to_string())).await.unwrap();
}

async fn next_json(ws: &mut Ws) -> Value {
    let frame = tokio::time::timeout(Duration::from_secs(5), ws.next()).await.expect("no frame in time");
    match frame {
        Some(Ok(Message::Text(text))) => serde_json::from_str(&text).unwrap(),
        Some(Ok(other)) => panic!("a text frame was expected, got {other:?}"),
        Some(Err(error)) => panic!("the socket failed: {error}"),
        None => panic!("the socket ended"),
    }
}

async fn until_type(ws: &mut Ws, wanted: &str) -> Value {
    loop {
        let value = next_json(ws).await;
        if value["type"].as_str() == Some(wanted) {
            return value;
        }
    }
}

async fn until_cancelled(ws: &mut Ws, id: u64) {
    loop {
        let value = next_json(ws).await;
        assert_ne!(value["type"].as_str(), Some("prompt"), "a prompt reached a socket that may not answer: {value}");
        if value["type"].as_str() == Some("task")
            && value["event"].as_str() == Some("cancelled")
            && value["task"]["id"].as_u64() == Some(id)
        {
            return;
        }
    }
}

async fn closed(ws: &mut Ws) -> bool {
    loop {
        let frame = tokio::time::timeout(Duration::from_secs(5), ws.next()).await.expect("no frame in time");
        match frame {
            None | Some(Ok(Message::Close(_))) => return true,
            Some(Ok(Message::Text(_))) => return false,
            _ => {}
        }
    }
}

async fn submit(h: &Harness, actor: &Actor, link: &str) -> u64 {
    let spec = TaskSpec {
        owner: actor.user,
        origin: Origin::Api { token: 0 },
        source: Source::Magnet(link.into()),
        engine: EngineHint::Auto,
        opts: TaskOptions::default(),
        dest: Destination::Mega,
    };
    h.web.core.submit(actor, None, spec).await.unwrap().0
}

#[tokio::test]
async fn foreign_origin_is_refused() {
    let h = harness("").await;
    let port = serve(&h).await;
    let owner = user(&h, OWNER).await;
    let read = token(&h, &owner, TokenScope::Read).await;

    assert_eq!(refused(port, Some("https://evil.example"), None).await, 403);

    let own = format!("http://127.0.0.1:{port}");
    let mut ws = socket(port, "", Some(&own), None).await;
    auth(&mut ws, &read).await;
    assert_eq!(next_json(&mut ws).await, json!({ "type": "ready" }));

    let session = h.web.core.open_session(owner.user, "test").await.unwrap();
    let cookie = format!("__Host-rmlx={}", session.cookie);
    assert_eq!(refused(port, None, Some(&cookie)).await, 403);
}

#[tokio::test]
async fn token_in_the_first_message() {
    let h = harness("").await;
    let port = serve(&h).await;
    let owner = user(&h, OWNER).await;
    let read = token(&h, &owner, TokenScope::Read).await;

    let mut ws = socket(port, "", None, None).await;
    auth(&mut ws, &read).await;
    assert_eq!(next_json(&mut ws).await, json!({ "type": "ready" }));

    let magnet = format!("magnet:?dn=x&xt=urn:btih:{}", "0".repeat(40));
    let id = submit(&h, &owner, &magnet).await;
    let added = until_type(&mut ws, "task").await;
    assert_eq!(added["event"], "added");
    assert_eq!(added["task"]["id"], id);
    assert!(!added.to_string().contains("magnet"));

    let mut ws = socket(port, "", None, None).await;
    auth(&mut ws, "rmlx_garbage").await;
    assert!(closed(&mut ws).await, "a garbage token must close the socket without a ready");

    let mut ws = socket(port, &format!("?token={read}"), None, None).await;
    ws.send(Message::binary(b"not json".to_vec())).await.unwrap();
    assert!(closed(&mut ws).await, "a token in the URL must not open the stream");
}

#[tokio::test]
async fn prompts_only_to_those_who_may_answer() {
    let h = harness("").await;
    let port = serve(&h).await;
    let owner = user(&h, OWNER).await;
    let other = user(&h, 202).await;

    let mut a = socket(port, "", None, None).await;
    auth(&mut a, &token(&h, &owner, TokenScope::Tasks).await).await;
    assert_eq!(next_json(&mut a).await, json!({ "type": "ready" }));
    let mut b = socket(port, "", None, None).await;
    auth(&mut b, &token(&h, &other, TokenScope::Tasks).await).await;
    assert_eq!(next_json(&mut b).await, json!({ "type": "ready" }));
    let mut c = socket(port, "", None, None).await;
    auth(&mut c, &token(&h, &owner, TokenScope::Read).await).await;
    assert_eq!(next_json(&mut c).await, json!({ "type": "ready" }));

    let id = submit(&h, &owner, "magnet:ask").await;
    let prompt = until_type(&mut a, "prompt").await;
    assert_eq!(prompt["task"], id);
    assert_eq!(prompt["prompt"]["Choose"]["options"], json!(["a", "b"]));

    h.web.core.cancel(&owner, None, TaskId(id)).await.unwrap();
    let ended = until_type(&mut a, "prompt_ended").await;
    assert_eq!(ended["id"], prompt["id"]);
    assert_eq!(ended["task"], prompt["task"]);
    until_cancelled(&mut c, id).await;
    let own = submit(&h, &other, "magnet:ask").await;
    assert_eq!(next_json(&mut b).await["task"]["id"], own, "nothing about the owner's task reaches another user");
}

#[tokio::test]
async fn revoked_token_ends_the_stream() {
    let h = harness("").await;
    let port = serve(&h).await;
    let owner = user(&h, OWNER).await;
    let minted = h.web.core.create_token(&owner, TokenScope::Read, "t", None).await.unwrap();

    let mut ws = socket(port, "", None, None).await;
    auth(&mut ws, &minted.token).await;
    assert_eq!(next_json(&mut ws).await, json!({ "type": "ready" }));

    h.web.core.revoke_token(&owner, &minted.record.id).await.unwrap();
    let frame = tokio::time::timeout(Duration::from_secs(2), ws.next()).await.expect("the socket stayed open");
    assert!(matches!(frame, None | Some(Ok(Message::Close(_)))), "the socket reached neither close nor end: {frame:?}");
}

#[tokio::test]
async fn others_tasks_and_prompts_need_the_admin_scope() {
    let h = harness("SUDO_USERS = [102]").await;
    let port = serve(&h).await;
    let (sudo, member) = (user(&h, 102).await, user(&h, 202).await);

    let mut tasks = socket(port, "", None, None).await;
    auth(&mut tasks, &token(&h, &sudo, TokenScope::Tasks).await).await;
    assert_eq!(next_json(&mut tasks).await, json!({ "type": "ready" }));
    let mut admin = socket(port, "", None, None).await;
    auth(&mut admin, &token(&h, &sudo, TokenScope::Admin).await).await;
    assert_eq!(next_json(&mut admin).await, json!({ "type": "ready" }));

    let id = submit(&h, &member, "magnet:ask").await;
    assert_eq!(until_type(&mut admin, "prompt").await["task"], id);

    h.web.core.cancel(&member, None, TaskId(id)).await.unwrap();
    until_cancelled(&mut admin, id).await;
    let own = submit(&h, &sudo, "magnet:ask").await;
    assert_eq!(until_type(&mut tasks, "task").await["task"]["id"], own, "the first event is about their own task");
}
