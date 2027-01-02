//! Tests the selector's data route over a real core and fake torrent engine, including forged `initData`.

use std::sync::Arc;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use axum::response::Response;
use http_body_util::BodyExt as _;
use rmlx_engine::registry::Registry;
use rmlx_types::{ChatRef, Destination, Downloader, EngineHint, Event, Origin, Source, Surface, TaskOptions, TaskSpec};
use serde_json::Value;

use crate::auth::init_data;
use crate::testing::{Harness, OWNER, OWNER_INIT_DATA};

fn request(method: Method, query: &str, body: &str) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(format!("/app/files/torrent?{query}"))
        .body(Body::from(body.to_owned()))
        .unwrap()
}

async fn json(response: Response) -> Value {
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&bytes).unwrap()
}

async fn text(response: Response) -> String {
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    String::from_utf8_lossy(&bytes).into_owned()
}

#[tokio::test]
async fn the_route_answers_the_owners_pending_selection() {
    let mut downloaders: Registry<dyn Downloader> = Registry::new([]);
    downloaders.register(Arc::new(rmlx_testkit::FakeTorrent::default()) as Arc<dyn Downloader>);
    let h = Harness::with_downloaders("", downloaders).await;
    let owner = h.actor(OWNER, Surface::Web).await;
    let mut events = h.web.core.events();
    let task = h
        .web
        .core
        .submit(
            &owner,
            None,
            TaskSpec {
                owner: owner.user,
                origin: Origin::Telegram { chat: ChatRef { chat: -100, thread: Some(7) }, message: 5 },
                source: Source::Magnet("magnet:?xt=urn:btih:fake".into()),
                engine: EngineHint::Auto,
                opts: TaskOptions { select: true, name: Some("pick".into()), ..TaskOptions::default() },
                dest: Destination::leech(),
            },
        )
        .await
        .unwrap();
    let prompt = loop {
        let event = events.recv().await.unwrap();
        if let Event::Prompt { id, .. } = *event {
            break id;
        }
    };
    let key = h.web.core.prompt_link(&owner, None, prompt).await.unwrap();
    let get = |prompt: u64| format!("prompt={prompt}&mode=get&key={key}");
    let selection = |prompt: u64| format!("prompt={prompt}&mode=selection&key={key}");

    let response = h.send(request(Method::GET, &format!("prompt={}&mode=get", prompt.0), "")).await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);

    let response = h.send(request(Method::GET, &get(prompt.0 + 99), "")).await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);

    let response = h.send(request(Method::GET, &get(prompt.0), "")).await;
    assert_eq!(response.status(), StatusCode::OK);
    let body = json(response).await;
    assert_eq!(body["engine"], "other");
    let names: Vec<&str> = body["files"].as_array().unwrap().iter().map(|f| f["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["a.bin", "b.bin", "c.bin"]);

    let response = h
        .send(request(
            Method::POST,
            &selection(prompt.0),
            r#"[{"id":0,"type":"file","selected":false},{"id":1,"type":"file","selected":false},{"id":2,"type":"file","selected":false}]"#,
        ))
        .await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);

    let response = h
        .send(request(
            Method::POST,
            &selection(prompt.0),
            r#"[{"id":0,"type":"file","selected":true},{"id":1,"type":"file","selected":false},{"id":2,"type":"file","selected":true}]"#,
        ))
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let body = json(response).await;
    assert_eq!(body["message"], "Your selection has been submitted successfully.");

    loop {
        let event = events.recv().await.unwrap();
        if let Event::PromptEnded { id, .. } = *event {
            assert_eq!(id, prompt);
            break;
        }
    }
    loop {
        let event = events.recv().await.unwrap();
        let ended = matches!(
            &*event,
            Event::TaskFailed { task: t, .. } | Event::TaskDone { task: t, .. } | Event::TaskCancelled(t) if *t == task
        );
        if ended {
            break;
        }
    }
    let ended = h.web.core.ended(task).unwrap();
    assert_eq!(ended.progress.total, 6144);
    assert_eq!(ended.progress.done, 6144);

    let response = h.send(request(Method::GET, &get(prompt.0), "")).await;
    assert!(matches!(response.status(), StatusCode::FORBIDDEN | StatusCode::GONE));
}

#[tokio::test]
async fn a_forged_init_data_is_refused_and_audited() {
    let h = Harness::new("").await;
    let with = |init: String| {
        let mut request = request(Method::GET, "prompt=1&mode=get", "");
        request.headers_mut().insert(init_data::HEADER, init.parse().unwrap());
        request
    };
    assert_ne!(h.send(with(OWNER_INIT_DATA.to_owned())).await.status(), StatusCode::UNAUTHORIZED);
    let forged = OWNER_INIT_DATA.replace("Owner", "Ownex");
    assert_eq!(h.send(with(forged)).await.status(), StatusCode::UNAUTHORIZED);
    let owner = h.actor(OWNER, Surface::Telegram).await;
    let log = h.web.core.audit_log(&owner, None, 10).await.unwrap();
    let entry = log.iter().find(|e| e.target.starts_with("init_data")).expect("the forgery is audited");
    assert_eq!((entry.actor.0, entry.result.as_str()), (0, "failed"));
}

#[tokio::test]
async fn the_page_renders_with_no_inline_script() {
    let h = Harness::new("").await;
    let response = h.send(Request::get("/app/files?prompt=1").body(Body::empty()).unwrap()).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CONTENT_TYPE], "text/html; charset=utf-8");
    let csp = response.headers()[header::CONTENT_SECURITY_POLICY].to_str().unwrap_or("");
    assert!(csp.contains("script-src 'self' https://telegram.org"), "the CSP holds {csp}");
    let page = text(response).await;
    assert!(!page.contains("<script>"));
    for banned in [" onclick=", "WZML", "fonts.googleapis"] {
        assert!(!page.contains(banned), "the selector page holds {banned}");
    }
}
