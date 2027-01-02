//! Tests every task route's scope boundary, and submit, list and cancel with the link kept out of responses.

use std::collections::HashMap;

use axum::body::Body;
use axum::http::Request;
use axum::http::StatusCode;
use axum::http::header::AUTHORIZATION;
use http_body_util::BodyExt;
use rmlx_types::{Destination, TokenScope};
use serde_json::Value;
use serde_json::json;

use crate::api::testing::{call, harness, token, user};
use crate::testing::{Harness, OWNER};

fn magnet() -> String {
    format!("magnet:?dn=x&xt=urn:btih:{}", "0".repeat(40))
}

fn covered(have: TokenScope, need: TokenScope) -> bool {
    matches!(
        (have, need),
        (TokenScope::Admin, _)
            | (TokenScope::Read, TokenScope::Read)
            | (TokenScope::Tasks, TokenScope::Read)
            | (TokenScope::Tasks, TokenScope::Tasks)
            | (TokenScope::Settings, TokenScope::Read)
            | (TokenScope::Settings, TokenScope::Settings)
    )
}

async fn text(h: &Harness, token: &str, uri: &str) -> String {
    let response =
        h.send(Request::get(uri).header(AUTHORIZATION, format!("Bearer {token}")).body(Body::empty()).unwrap()).await;
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    String::from_utf8_lossy(&bytes).into_owned()
}

#[tokio::test]
async fn scope_boundaries() {
    let h = harness("").await;
    let owner = user(&h, OWNER).await;
    let scopes = [TokenScope::Read, TokenScope::Tasks, TokenScope::Settings, TokenScope::Admin];
    let mut tokens = HashMap::new();
    for scope in scopes {
        tokens.insert(scope, token(&h, &owner, scope).await);
    }

    let rows: &[(&str, &str, Option<Value>, TokenScope)] = &[
        ("POST", "/api/v1/tasks", Some(json!({"link": magnet(), "args": "-n x"})), TokenScope::Tasks),
        ("GET", "/api/v1/tasks", None, TokenScope::Read),
        ("GET", "/api/v1/tasks?all", None, TokenScope::Admin),
        ("DELETE", "/api/v1/tasks/999", None, TokenScope::Tasks),
        ("POST", "/api/v1/tasks/999/force", None, TokenScope::Tasks),
    ];
    for (method, uri, body, need) in rows {
        for scope in scopes {
            let (status, error) = call(&h, &tokens[&scope], method, uri, body.clone()).await;
            if covered(scope, *need) {
                assert!(
                    status != StatusCode::UNAUTHORIZED && status != StatusCode::FORBIDDEN,
                    "{method} {uri} with a {scope:?} token answered {status}"
                );
            } else {
                assert_eq!(status, StatusCode::FORBIDDEN, "{method} {uri} with a {scope:?} token");
                assert_eq!(error, json!({"error": "web_api.scope"}), "{method} {uri} with a {scope:?} token");
            }
        }
    }

    let response = h.send(Request::get("/api/v1/tasks").body(Body::empty()).unwrap()).await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn submit_list_cancel() {
    let h = harness("").await;
    let owner = user(&h, OWNER).await;
    let owner_token = token(&h, &owner, TokenScope::Tasks).await;

    let (status, body) =
        call(&h, &owner_token, "POST", "/api/v1/tasks", Some(json!({"link": magnet(), "args": "-n x"}))).await;
    assert_eq!(status, StatusCode::CREATED);
    let id = body["id"].as_u64().unwrap();

    let (status, list) = call(&h, &owner_token, "GET", "/api/v1/tasks", None).await;
    assert_eq!(status, StatusCode::OK);
    let task = list.as_array().unwrap().iter().find(|t| t["id"].as_u64() == Some(id)).unwrap();
    assert!(task.get("state").is_some());
    assert!(task.get("source").is_none());
    assert!(!text(&h, &owner_token, "/api/v1/tasks").await.contains("magnet:"));

    let (status, _) = call(&h, &owner_token, "DELETE", &format!("/api/v1/tasks/{id}"), None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    let (status, body) = call(&h, &owner_token, "POST", "/api/v1/tasks", Some(json!({"link": magnet()}))).await;
    assert_eq!(status, StatusCode::CREATED);
    let id = body["id"].as_u64().unwrap();

    let other = user(&h, 202).await;
    let other_token = token(&h, &other, TokenScope::Tasks).await;
    let (status, _) = call(&h, &other_token, "DELETE", &format!("/api/v1/tasks/{id}"), None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let (status, body) = call(&h, &other_token, "POST", "/api/v1/tasks", Some(json!({"link": magnet()}))).await;
    assert_eq!(status, StatusCode::CREATED);
    let own = body["id"].as_u64().unwrap();
    let (status, _) = call(&h, &other_token, "DELETE", &format!("/api/v1/tasks/{own}"), None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn a_submit_naming_no_cloud_follows_default_upload_round_a_switched_off_one() {
    let (drive, rclone) = (Destination::GDrive { id: None, index: None }, Destination::Rclone { path: None });
    for (config, dest) in [
        ("", rclone.clone()),
        ("DEFAULT_UPLOAD = \"gd\"", drive.clone()),
        ("DISABLE_RCLONE = true", drive),
        ("DEFAULT_UPLOAD = \"gd\"\nDISABLE_GDRIVE = true", rclone),
    ] {
        let h = harness(config).await;
        let owner = user(&h, OWNER).await;
        let owner_token = token(&h, &owner, TokenScope::Tasks).await;
        let body = Some(json!({"link": magnet()}));
        let (status, _) = call(&h, &owner_token, "POST", "/api/v1/tasks", body).await;
        assert_eq!(status, StatusCode::CREATED, "{config}");
        let tasks = h.web.core.list(&owner, None, false).await.unwrap();
        assert_eq!(tasks[0].dest, dest, "{config}");
    }
    let h = harness("DISABLE_GDRIVE = true").await;
    let owner = user(&h, OWNER).await;
    let owner_token = token(&h, &owner, TokenScope::Tasks).await;
    let body = Some(json!({"link": magnet(), "args": "-up gd"}));
    let (status, _) = call(&h, &owner_token, "POST", "/api/v1/tasks", body).await;
    assert!(status.is_client_error(), "{status}");
}

#[tokio::test]
async fn a_category_leads_to_its_drive_folder_and_an_unknown_one_is_refused() {
    let h = harness("GDRIVE_ID = \"0AbCdEfGhIjKlMnOpQr\"\nINDEX_URL = \"https://idx\"").await;
    let owner = user(&h, OWNER).await;
    let owner_token = token(&h, &owner, TokenScope::Tasks).await;
    let submit = async |args: &str| {
        let body = Some(json!({"link": magnet(), "args": args}));
        call(&h, &owner_token, "POST", "/api/v1/tasks", body).await
    };
    assert_eq!(submit("-gc Root").await.0, StatusCode::CREATED);
    let root = Destination::GDrive { id: Some("0AbCdEfGhIjKlMnOpQr".into()), index: Some("https://idx".into()) };
    assert_eq!(h.web.core.list(&owner, None, false).await.unwrap()[0].dest, root);
    for (args, key) in [("-gc Films", "gate.unknown_category"), ("-gc gdl", "gate.category_picker")] {
        let (status, error) = submit(args).await;
        assert_eq!((status.is_client_error(), error), (true, json!({"error": key})), "{args}");
    }
}
