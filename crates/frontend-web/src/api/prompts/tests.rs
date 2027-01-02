//! Tests that only the task's owner can answer its prompt over the API.

use axum::http::StatusCode;
use rmlx_types::{Destination, EngineHint, Event, Origin, Source, TaskOptions, TaskSpec, TokenScope};
use serde_json::json;

use crate::api::testing::{call, harness_with_plugins, token, user};
use crate::testing::OWNER;

#[tokio::test]
async fn answering_a_prompt() {
    let h = harness_with_plugins("").await;
    let owner = user(&h, OWNER).await;
    let mut events = h.web.core.events();
    let spec = TaskSpec {
        owner: owner.user,
        origin: Origin::Api { token: 0 },
        source: Source::Magnet("magnet:ask".into()),
        engine: EngineHint::Auto,
        opts: TaskOptions::default(),
        dest: Destination::Mega,
    };
    let task = h.web.core.submit(&owner, None, spec).await.unwrap();

    let mut prompt = None;
    while prompt.is_none() {
        match events.recv().await {
            Ok(event) => {
                if let Event::Prompt { id, task: asked, .. } = *event {
                    assert_eq!(asked, task);
                    prompt = Some(id);
                }
            }
            Err(error) => panic!("the event stream ended: {error:?}"),
        }
    }
    let uri = format!("/api/v1/prompts/{}", prompt.unwrap().0);

    let read = token(&h, &owner, TokenScope::Read).await;
    let (status, _) = call(&h, &read, "POST", &uri, Some(json!({ "Chosen": 0 }))).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "a read token can't answer");

    let other = user(&h, 202).await;
    let other_tasks = token(&h, &other, TokenScope::Tasks).await;
    let (status, _) = call(&h, &other_tasks, "POST", &uri, Some(json!({ "Chosen": 0 }))).await;
    assert!(
        status == StatusCode::FORBIDDEN || status == StatusCode::NOT_FOUND,
        "another user's token can't answer, got {status}"
    );

    let owner_tasks = token(&h, &owner, TokenScope::Tasks).await;
    let (status, _) = call(&h, &owner_tasks, "POST", &uri, Some(json!({ "Chosen": 0 }))).await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    let (status, _) = call(&h, &owner_tasks, "POST", &uri, Some(json!({ "Chosen": 0 }))).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "the prompt ended with the answer");
}
