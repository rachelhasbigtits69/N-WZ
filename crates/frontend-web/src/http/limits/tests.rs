//! Tests the per-token and per-address rate limits and the body cap through the whole stack.

use std::net::SocketAddr;
use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::extract::{ConnectInfo, Request};
use axum::http::{StatusCode, header};
use axum::routing::{get, post};
use bytes::Bytes;
use tower::ServiceExt;

use crate::http::Live;
use crate::http::layers_limits;
use crate::http::limits::Limits;

async fn echo(bytes: Bytes) -> String {
    bytes.len().to_string()
}

fn stack() -> Router {
    let routes = Router::new().route("/x", get(|| async { "x" })).route("/api/v1/x", post(echo));
    let live = Live { read: Arc::new(|_| None), stream_base: Arc::new(|| None) };
    layers_limits(routes, live, Limits { address: 2, ..Default::default() })
}

fn request(method: &str, path: &str, ip: [u8; 4], length: Option<usize>, body: Body) -> Request {
    let mut builder = Request::builder().method(method).uri(path);
    if let Some(length) = length {
        builder = builder.header(header::CONTENT_LENGTH, length);
    }
    let mut request = builder.body(body).expect("request");
    request.extensions_mut().insert(ConnectInfo(SocketAddr::from((ip, 443))));
    request
}

#[tokio::test]
async fn per_token_limit() {
    let routes = Router::new().route("/api/v1/x", get(|| async { "x" }));
    let live = Live { read: Arc::new(|_| None), stream_base: Arc::new(|| None) };
    let stack = layers_limits(routes, live, Limits { token: 1, ..Default::default() });
    let call = |ip: [u8; 4]| {
        let mut request = request("GET", "/api/v1/x", ip, None, Body::empty());
        request.headers_mut().insert(header::AUTHORIZATION, "Bearer rmlx_1_abc".parse().expect("header"));
        stack.clone().oneshot(request)
    };
    assert_eq!(call([198, 51, 100, 1]).await.expect("service").status(), StatusCode::OK);
    assert_eq!(call([203, 0, 113, 9]).await.expect("service").status(), StatusCode::TOO_MANY_REQUESTS);
}

#[tokio::test]
async fn per_address_limit() {
    let stack = stack();
    let first = [198, 51, 100, 1];
    for _ in 0..2 {
        let response = stack.clone().oneshot(request("GET", "/x", first, None, Body::empty())).await.expect("service");
        assert_eq!(response.status(), StatusCode::OK);
    }
    let response = stack.clone().oneshot(request("GET", "/x", first, None, Body::empty())).await.expect("service");
    assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
    let retry = response.headers().get(header::RETRY_AFTER).expect("retry-after");
    assert!(retry.to_str().expect("text").parse::<u64>().expect("seconds") >= 1);

    let other = [198, 51, 100, 2];
    let response = stack.clone().oneshot(request("GET", "/x", other, None, Body::empty())).await.expect("service");
    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn body_cap() {
    let stack = stack();
    let over = vec![0u8; 2 * 1024 * 1024];

    let response = stack
        .clone()
        .oneshot(request("POST", "/api/v1/x", [198, 51, 100, 1], Some(over.len()), Body::from(over.clone())))
        .await
        .expect("service");
    assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);

    let response = stack
        .clone()
        .oneshot(request("POST", "/api/v1/x", [198, 51, 100, 2], None, Body::from(over)))
        .await
        .expect("service");
    assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);

    let small = vec![0u8; 1024];
    let response = stack
        .clone()
        .oneshot(request("POST", "/api/v1/x", [198, 51, 100, 3], None, Body::from(small)))
        .await
        .expect("service");
    assert_eq!(response.status(), StatusCode::OK);
}
