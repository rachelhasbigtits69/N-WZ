//! Tests that one multicall polls all downloads and a pushed completion wakes the follower early.

use std::sync::Arc;
use std::time::Duration;

use rmlx_types::Secret;
use serde_json::json;

use super::{Poller, Rpc, RpcError, listen};
use crate::testing::{Fake, SECRET};

fn poller(fake: &Fake) -> Arc<Poller> {
    Poller::new(Rpc::new(fake.port, &Secret::new(SECRET)).unwrap())
}

#[tokio::test]
async fn one_multicall_polls_every_live_download() {
    let fake = Fake::start();
    fake.set("a", json!({"status": "active", "totalLength": "100", "completedLength": "40"}));
    let poller = poller(&fake);
    let (mut a, missing) = (poller.follow("a"), poller.follow("gone"));
    poller.tick().await.unwrap();

    let requests = fake.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0]["method"], "system.multicall");
    assert_eq!(requests[0]["params"][0].as_array().unwrap().len(), 2);
    let status = a.polls.borrow_and_update().clone().unwrap().unwrap();
    assert_eq!((status.total_length, status.completed_length), (100, 40));
    assert!(matches!(missing.polls.borrow().clone(), Some(Err(RpcError::Aria2 { .. }))));

    drop((a, missing));
    poller.tick().await.unwrap();
    assert_eq!(fake.requests().len(), 1, "polled with nothing followed");
    let wrong = Rpc::new(fake.port, &Secret::new("nope")).unwrap();
    assert_eq!(
        wrong.call("aria2.getVersion", vec![]).await,
        Err(RpcError::Aria2 { code: 1, message: "Unauthorized".into() })
    );
}

#[tokio::test]
async fn a_pushed_completion_wakes_the_follower_before_the_next_tick() {
    let fake = Fake::start();
    fake.set("g", json!({"status": "active"}));
    let poller = poller(&fake);
    let mut follow = poller.follow("g");
    let notices = Arc::clone(&poller);
    let port = fake.port;
    tokio::spawn(async move { listen(port, |n| notices.notice(&n)).await });
    let running = Arc::clone(&poller);
    tokio::spawn(async move { running.run(Duration::from_secs(3600)).await });
    fake.listening().await;
    follow.polls.changed().await.unwrap();

    fake.set("g", json!({"status": "complete"}));
    fake.push("onDownloadComplete", "g");
    let woke = tokio::time::timeout(Duration::from_secs(2), follow.polls.changed()).await;
    assert!(woke.is_ok(), "no poll after the notification");
    assert_eq!(follow.polls.borrow().clone().unwrap().unwrap().status, "complete");
}
