//! Tests security headers, CORS, client address behind trusted proxies and request timeouts through the whole stack.

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::extract::{ConnectInfo, Request};
use axum::http::{HeaderMap, HeaderValue, header};
use axum::response::Response;
use axum::routing::get;
use http_body_util::BodyExt;
use rmlx_types::OptionValue;
use tower::ServiceExt;

use crate::http::Live;
use crate::http::client_ip::{self, ClientIp, Proxy};
use crate::http::layers_with;

fn list<const N: usize>(entries: [&str; N]) -> OptionValue {
    OptionValue::List(entries.into_iter().map(|entry| OptionValue::Str(entry.to_owned())).collect())
}

fn live(settings: &[(&'static str, OptionValue)]) -> Live {
    let settings = Arc::new(settings.iter().cloned().collect::<HashMap<_, _>>());
    Live {
        read: {
            let settings = settings.clone();
            Arc::new(move |key| settings.get(key).cloned())
        },
        stream_base: Arc::new(|| None),
    }
}

fn stack(settings: &[(&'static str, OptionValue)]) -> Router<()> {
    let routes = Router::new()
        .route("/x", get(|| async { "x" }))
        .route("/ip", get(|ip: ClientIp| async move { ip.0.to_string() }))
        .route("/app/files/torrent", get(|| async { "sel" }));
    layers_with(routes, live(settings))
}

fn request(path: &str, headers: &[(&str, &str)]) -> Request<Body> {
    let mut builder = Request::get(path);
    for (name, value) in headers {
        builder = builder.header(*name, *value);
    }
    builder.body(Body::empty()).expect("request")
}

async fn body(response: Response) -> String {
    let bytes = response.into_body().collect().await.expect("body");
    String::from_utf8_lossy(&bytes.to_bytes()).into_owned()
}

fn ip(text: &str) -> IpAddr {
    text.parse().expect("ip")
}

#[tokio::test]
async fn headers_and_cors() {
    let off = stack(&[]);

    let response = off.clone().oneshot(request("/x", &[])).await.expect("service");
    let csp = response.headers()[header::CONTENT_SECURITY_POLICY].to_str().expect("csp");
    assert!(csp.contains("script-src 'self';"));
    assert!(!csp.contains("script-src 'self' 'unsafe-inline'"));
    assert!(!csp.contains("unsafe-eval"));
    assert!(csp.contains("frame-ancestors 'none'"));
    assert_eq!(response.headers()[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
    assert_eq!(response.headers()[header::REFERRER_POLICY], "no-referrer");
    assert_eq!(response.headers()[header::X_FRAME_OPTIONS], "DENY");

    let response = off.clone().oneshot(request("/app/files/torrent", &[])).await.expect("service");
    let csp = response.headers()[header::CONTENT_SECURITY_POLICY].to_str().expect("csp");
    assert!(csp.contains("script-src 'self' https://telegram.org;"));
    assert!(csp.contains("frame-ancestors https://web.telegram.org https://*.telegram.org"));
    assert!(response.headers().get(header::X_FRAME_OPTIONS).is_none());

    let response = off.clone().oneshot(request("/x", &[("origin", "https://evil.example")])).await.expect("service");
    assert!(response.headers().get(header::ACCESS_CONTROL_ALLOW_ORIGIN).is_none());

    let listed = stack(&[("CORS_ORIGINS", list(["https://app.example.com/"]))]);
    let response =
        listed.clone().oneshot(request("/x", &[("origin", "https://app.example.com")])).await.expect("service");
    assert_eq!(response.headers()[header::ACCESS_CONTROL_ALLOW_ORIGIN], "https://app.example.com");
    assert_eq!(response.headers()[header::ACCESS_CONTROL_ALLOW_CREDENTIALS], "true");

    let wildcard = stack(&[("CORS_ORIGINS", list(["*"]))]);
    let response = wildcard.oneshot(request("/x", &[("origin", "https://app.example.com")])).await.expect("service");
    assert!(response.headers().get(header::ACCESS_CONTROL_ALLOW_ORIGIN).is_none());
}

#[test]
fn client_address() {
    let untrusted: Vec<Proxy> = Vec::new();
    let mut headers = HeaderMap::new();
    headers.insert("x-forwarded-for", HeaderValue::from_static("1.2.3.4"));
    assert_eq!(client_ip::client_ip(ip("203.0.113.9"), &headers, &untrusted), ip("203.0.113.9"));

    let trusted: Vec<Proxy> = ["10.0.0.0/8"].into_iter().filter_map(Proxy::parse).collect();
    let mut headers = HeaderMap::new();
    headers.insert("x-forwarded-for", HeaderValue::from_static("6.6.6.6, 1.2.3.4, 10.0.0.3"));
    assert_eq!(client_ip::client_ip(ip("10.0.0.2"), &headers, &trusted), ip("1.2.3.4"));

    let mut headers = HeaderMap::new();
    headers.insert("x-real-ip", HeaderValue::from_static("5.6.7.8"));
    assert_eq!(client_ip::client_ip(ip("10.0.0.2"), &headers, &trusted), ip("5.6.7.8"));
    assert_eq!(client_ip::client_ip(ip("203.0.113.9"), &headers, &untrusted), ip("203.0.113.9"));
}

#[tokio::test]
async fn resolved_client_ip() {
    let stack = stack(&[("TRUSTED_PROXIES", list(["10.0.0.0/8"]))]);
    let mut request = request("/ip", &[("x-forwarded-for", "6.6.6.6, 1.2.3.4, 10.0.0.3")]);
    request.extensions_mut().insert(ConnectInfo(SocketAddr::from(([10, 0, 0, 2], 443))));
    let response = stack.oneshot(request).await.expect("service");
    assert_eq!(body(response).await, "1.2.3.4");
}

#[tokio::test]
async fn connections_that_send_nothing_make_room_for_a_request() {
    use std::time::Duration;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::{TcpListener, TcpStream};

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let at = listener.local_addr().unwrap();
    let caps = super::Caps { all: 4, each: 1, head: Duration::from_millis(200) };
    let stop = tokio_util::sync::CancellationToken::new();
    tokio::spawn(super::serve_with(stack(&[]), live(&[]), listener, stop, caps));
    let mut idle = Vec::new();
    for _ in 0..8 {
        idle.push(TcpStream::connect(at).await.unwrap());
    }
    let answered = async {
        let mut stream = TcpStream::connect(at).await.unwrap();
        stream.write_all(b"GET /x HTTP/1.1\r\nhost: x\r\nconnection: close\r\n\r\n").await.unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).await.unwrap();
        answer
    };
    let answer = tokio::time::timeout(Duration::from_secs(5), answered).await.expect("the panel is blocked");
    assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
}

#[test]
fn one_address_is_capped_but_never_a_proxy_or_tunnel() {
    let mut peers = super::Peers::default();
    let held: Vec<_> = (0..2).map(|_| peers.admit(ip("203.0.113.9"), 2)).collect();
    assert!(held.iter().all(Option::is_some) && peers.admit(ip("203.0.113.9"), 2).is_none());
    assert!(peers.admit(ip("203.0.113.8"), 2).is_some(), "another address has its own room");
    let v6: Vec<_> = (0..3).map(|n| peers.admit(ip(&format!("2001:db8::{n}")), 2)).collect();
    assert!(v6[1].is_some() && v6[2].is_none(), "a /64 is one address");
    drop(held);
    assert!(peers.admit(ip("203.0.113.9"), 2).is_some());
    let live = live(&[("TRUSTED_PROXIES", list(["198.51.100.0/24"]))]);
    for (at, shared) in [("127.0.0.1", true), ("172.17.0.2", true), ("198.51.100.7", true), ("203.0.113.9", false)] {
        assert_eq!(super::shared(ip(at), &live), shared, "{at}");
    }
}

#[tokio::test(start_paused = true)]
async fn only_mcp_waits_past_a_minute() {
    let slow = || async {
        tokio::time::sleep(std::time::Duration::from_secs(125)).await;
        "done"
    };
    let app = layers_with(Router::new().route("/mcp", get(slow)).route("/x", get(slow)), live(&[]));
    let peer = |mut r: Request<Body>| {
        r.extensions_mut().insert(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 1))));
        r
    };
    assert_eq!(app.clone().oneshot(peer(request("/x", &[]))).await.unwrap().status(), 408);
    assert_eq!(body(app.oneshot(peer(request("/mcp", &[]))).await.unwrap()).await, "done");
}
