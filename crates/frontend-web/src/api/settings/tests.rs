//! Tests that secrets read back masked everywhere and that core role checks apply behind any token scope.

use axum::http::StatusCode;
use rmlx_types::TokenScope;
use serde_json::{Value, json};

use crate::api::testing::{call, harness_with_plugins, token, user};
use crate::testing::OWNER;

#[tokio::test]
async fn secrets_are_masked() {
    let h = harness_with_plugins("").await;
    let owner = user(&h, OWNER).await;
    let admin = token(&h, &owner, TokenScope::Admin).await;

    let (status, body) = call(
        &h,
        &admin,
        "PUT",
        "/api/v1/settings/bot/TELEGRAM_HASH",
        Some(json!({ "value": "0123456789abcdef-secret" })),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(body, Value::Null, "a PUT never echoes the value");

    let (status, one) = call(&h, &admin, "GET", "/api/v1/settings/bot/TELEGRAM_HASH", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(one, json!({ "key": "TELEGRAM_HASH", "value": "***cret" }));

    for uri in ["/api/v1/settings/bot", "/api/v1/audit"] {
        let (status, shown) = call(&h, &admin, "GET", uri, None).await;
        assert_eq!(status, StatusCode::OK, "{uri}");
        assert!(!shown.to_string().contains("0123456789abcdef"), "{uri} shows the secret");
    }
}

#[tokio::test]
async fn roles_still_apply() {
    let h = harness_with_plugins("SUDO_USERS = [102]").await;
    let (owner, sudo) = (user(&h, OWNER).await, user(&h, 102).await);
    let owner_admin = token(&h, &owner, TokenScope::Admin).await;
    let sudo_admin = token(&h, &sudo, TokenScope::Admin).await;

    let (status, _) = call(
        &h,
        &sudo_admin,
        "PUT",
        "/api/v1/settings/bot/TELEGRAM_HASH",
        Some(json!({ "value": "123456789abcdef-sudo" })),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "an owner-edited setting refuses a sudo user");

    let (status, _) = call(&h, &sudo_admin, "PUT", "/api/v1/settings/bot/QUEUE_ALL", Some(json!({ "value": 3 }))).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "a sudo-edited setting takes a sudo user");

    let owner_settings = token(&h, &owner, TokenScope::Settings).await;
    let (status, _) = call(
        &h,
        &owner_settings,
        "POST",
        "/api/v1/plugins",
        Some(json!({ "from": "github", "source": "someone/fixture" })),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "a settings token can't install a plugin");

    let (status, _) = call(
        &h,
        &owner_admin,
        "POST",
        "/api/v1/plugins",
        Some(json!({ "from": "github", "source": "someone/fixture" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, log) = call(&h, &owner_admin, "GET", "/api/v1/audit", None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(log.to_string().contains("plugin_install"), "the install is in the log");

    let (status, _) = call(&h, &sudo_admin, "GET", "/api/v1/audit", None).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "the audit log is the owner's");
}
