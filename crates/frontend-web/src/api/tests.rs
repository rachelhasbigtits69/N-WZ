//! Tests every prompt, settings, plugin and audit route against every token scope, with needed scopes written out by
//! hand.

use std::collections::HashMap;

use axum::http::StatusCode;
use rmlx_types::TokenScope;
use serde_json::{Value, json};

use crate::api::testing::{call, harness_with_plugins, token, user};
use crate::testing::OWNER;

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

#[tokio::test]
async fn scope_boundaries() {
    let h = harness_with_plugins("").await;
    let owner = user(&h, OWNER).await;
    let scopes = [TokenScope::Read, TokenScope::Tasks, TokenScope::Settings, TokenScope::Admin];
    let mut tokens = HashMap::new();
    for scope in scopes {
        tokens.insert(scope, token(&h, &owner, scope).await);
    }

    let rows: &[(&str, &str, Option<Value>, TokenScope)] = &[
        ("POST", "/api/v1/prompts/1", Some(json!({"Chosen": 0})), TokenScope::Tasks),
        ("GET", "/api/v1/settings/user", None, TokenScope::Read),
        ("GET", "/api/v1/settings/user/DEFAULT_LANG", None, TokenScope::Read),
        ("PUT", "/api/v1/settings/user/DEFAULT_LANG", Some(json!({"value": null})), TokenScope::Settings),
        ("GET", "/api/v1/settings/bot", None, TokenScope::Admin),
        ("GET", "/api/v1/settings/bot/QUEUE_ALL", None, TokenScope::Admin),
        ("PUT", "/api/v1/settings/bot/QUEUE_ALL", Some(json!({"value": 2})), TokenScope::Admin),
        ("GET", "/api/v1/plugins", None, TokenScope::Admin),
        ("GET", "/api/v1/plugins/marketplace?refresh=true", None, TokenScope::Admin),
        ("POST", "/api/v1/plugins", Some(json!({"from": "github", "source": "someone/fixture"})), TokenScope::Admin),
        ("GET", "/api/v1/plugins/fixture/card", None, TokenScope::Admin),
        ("POST", "/api/v1/plugins/fixture/approve", None, TokenScope::Admin),
        ("POST", "/api/v1/plugins/fixture/enable", None, TokenScope::Admin),
        ("POST", "/api/v1/plugins/fixture/disable", None, TokenScope::Admin),
        ("POST", "/api/v1/plugins/fixture/update", None, TokenScope::Admin),
        ("DELETE", "/api/v1/plugins/fixture", None, TokenScope::Admin),
        ("GET", "/api/v1/plugins/fixture/settings", None, TokenScope::Admin),
        ("PUT", "/api/v1/plugins/fixture/settings/token", Some(json!({"value": "x"})), TokenScope::Admin),
        ("GET", "/api/v1/audit?count=10", None, TokenScope::Admin),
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
                assert_eq!(error, json!({ "error": "web_api.scope" }), "{method} {uri} with a {scope:?} token");
            }
        }
    }
}
