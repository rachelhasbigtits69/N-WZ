//! Tests the daemon proxy against a fake daemon: access, credentials, cookies, path climbing, cross-site posts and the
//! page policy.

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

use axum::body::Body;
use axum::http::{Request, StatusCode};
use rmlx_testkit::FakeDaemonUi;
use rmlx_types::{Secret, Surface, Upstream};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use crate::testing::{Harness, OWNER};

const SUDO: i64 = 102;

struct Fake {
    addr: SocketAddr,
    seen: Arc<Mutex<Vec<String>>>,
}

async fn fake() -> Fake {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&seen);
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let mut buf = vec![0; 8192];
            let n = stream.read(&mut buf).await.unwrap_or(0);
            log.lock().unwrap().push(String::from_utf8_lossy(&buf[..n]).to_lowercase());
            let reply = format!(
                "HTTP/1.1 302 Found\r\nSet-Cookie: __Host-rmlx=evil; Path=/\r\nLocation: http://127.0.0.1:{}/login\r\n\
                 Content-Length: 0\r\nConnection: close\r\n\r\n",
                addr.port()
            );
            let _ = stream.write_all(reply.as_bytes()).await;
        }
    });
    Fake { addr, seen }
}

async fn harness(config: &str, fake: &Fake) -> Harness {
    let mut h = Harness::new(&format!("SUDO_USERS = [{SUDO}]\n{config}")).await;
    let upstream = Upstream { addr: fake.addr, headers: vec![("cookie".into(), Secret::new("SID=daemon"))] };
    h.web.daemons = vec![Arc::new(FakeDaemonUi { name: "qbit".into(), upstream })];
    h
}

async fn cookie(h: &Harness, id: i64) -> String {
    let actor = h.actor(id, Surface::Web).await;
    format!("__Host-rmlx={}", h.web.core.open_session(actor.user, "test").await.unwrap().cookie)
}

fn get(path: &str, cookie: &str) -> axum::http::request::Builder {
    Request::builder().uri(path).header("cookie", cookie)
}

async fn status(h: &Harness, request: Request<Body>) -> StatusCode {
    h.send(request).await.status()
}

#[tokio::test]
async fn a_switched_off_qbittorrent_is_never_reached() {
    let daemon = fake().await;
    for switch in ["DISABLE_QBIT", "DISABLE_TORRENTS"] {
        let h = harness(&format!("DAEMON_WEB_UI = true\n{switch} = true"), &daemon).await;
        let owner = cookie(&h, OWNER).await;
        assert_eq!(status(&h, get("/qbit/", &owner).body(Body::empty()).unwrap()).await, StatusCode::NOT_FOUND);
    }
    assert!(daemon.seen.lock().unwrap().is_empty());
}

#[tokio::test]
async fn only_the_owner_reaches_it_and_only_when_it_is_on() {
    let daemon = fake().await;
    let off = harness("", &daemon).await;
    let owner = cookie(&off, OWNER).await;
    assert_eq!(status(&off, get("/qbit/", &owner).body(Body::empty()).unwrap()).await, StatusCode::NOT_FOUND);

    let on = harness("DAEMON_WEB_UI = true", &daemon).await;
    let (owner, sudo) = (cookie(&on, OWNER).await, cookie(&on, SUDO).await);
    assert_eq!(status(&on, get("/qbit/", &sudo).body(Body::empty()).unwrap()).await, StatusCode::FORBIDDEN);
    assert_eq!(status(&on, Request::get("/qbit/").body(Body::empty()).unwrap()).await, StatusCode::UNAUTHORIZED);
    assert!(daemon.seen.lock().unwrap().is_empty(), "a refused request reached the daemon");
    assert_eq!(status(&on, get("/qbit/", &owner).body(Body::empty()).unwrap()).await, StatusCode::FOUND);
}

#[tokio::test]
async fn the_daemon_gets_its_own_login_and_sets_no_cookie_here() {
    let daemon = fake().await;
    let h = harness("DAEMON_WEB_UI = true", &daemon).await;
    let owner = cookie(&h, OWNER).await;
    let request = get("/qbit/api/v2/app/version?x=1", &format!("{owner}; theme=dark"))
        .header("authorization", "Bearer rmlx_1_secret")
        .header("host", "evil.example")
        .header("x-forwarded-for", "9.9.9.9")
        .body(Body::empty())
        .unwrap();
    let response = h.send(request).await;
    assert!(response.headers().get("set-cookie").is_none(), "the daemon set a cookie on the bot's domain");
    assert_eq!(response.headers()["location"], "/qbit/login");

    let seen = daemon.seen.lock().unwrap().remove(0);
    let port = daemon.addr.port();
    assert!(seen.starts_with("get /api/v2/app/version?x=1 "), "{seen}");
    for want in
        [format!("host: 127.0.0.1:{port}"), format!("origin: http://127.0.0.1:{port}"), "cookie: sid=daemon".into()]
    {
        assert!(seen.contains(&want.to_lowercase()), "{want} missing from {seen}");
    }
    for leaked in ["__host-rmlx", "theme=dark", "authorization", "evil.example", "x-forwarded-for", "bearer"] {
        assert!(!seen.contains(leaked), "{leaked} reached the daemon: {seen}");
    }
}

#[tokio::test]
async fn paths_cannot_climb_and_cross_site_posts_never_reach_the_daemon() {
    let daemon = fake().await;
    let h = harness("DAEMON_WEB_UI = true", &daemon).await;
    let owner = cookie(&h, OWNER).await;
    for path in ["/qbit/a/../b", "/qbit/a/%2e%2e/b", "/qbit/a%2f..%2fb", "/qbit/a%00b", "/qbit/a%20b"] {
        let request = get(path, &owner).body(Body::empty()).unwrap();
        assert_eq!(status(&h, request).await, StatusCode::BAD_REQUEST, "{path}");
    }
    let cross = get("/qbit/api/v2/torrents/delete", &owner)
        .method("POST")
        .header("sec-fetch-site", "cross-site")
        .body(Body::empty())
        .unwrap();
    assert_eq!(status(&h, cross).await, StatusCode::FORBIDDEN);
    for path in ["/qbit/api/v2/app/setPreferences?json=%7B%7D", "/qbit/?a=b"] {
        let link = get(path, &owner).header("sec-fetch-site", "cross-site").body(Body::empty()).unwrap();
        assert_eq!(status(&h, link).await, StatusCode::FORBIDDEN, "{path}");
    }
    assert!(daemon.seen.lock().unwrap().is_empty(), "a refused request reached the daemon");
    let same = get("/qbit/api/v2/torrents/delete", &owner)
        .method("POST")
        .header("sec-fetch-site", "same-origin")
        .body(Body::empty())
        .unwrap();
    assert_eq!(status(&h, same).await, StatusCode::FOUND);
}

#[test]
fn the_policy_keeps_the_port_and_refuses_userinfo() {
    assert_eq!(super::authority("https://RMLX.example:8443/x").as_deref(), Some("rmlx.example:8443"));
    assert_eq!(super::authority("https://a@evil.example/"), None);
}

#[test]
fn only_sabnzbds_page_may_build_scripts_from_text() {
    let (nzb, qbit) = (super::policy(Some("rmlx.example"), "nzb"), super::policy(Some("rmlx.example"), "qbit"));
    assert!(nzb.contains("script-src rmlx.example/nzb/ 'unsafe-inline' 'unsafe-eval';"), "{nzb}");
    assert!(nzb.contains("font-src rmlx.example/nzb/ data:;"), "{nzb}");
    assert!(!qbit.contains("unsafe-eval") && qbit.contains("font-src rmlx.example/qbit/;"), "{qbit}");
}

#[tokio::test]
async fn the_ui_is_kept_to_its_own_path() {
    let daemon = fake().await;
    let h = harness("DAEMON_WEB_UI = true\nBASE_URL = \"https://rmlx.example\"", &daemon).await;
    let owner = cookie(&h, OWNER).await;
    let response = h.send(get("/qbit/", &owner).body(Body::empty()).unwrap()).await;
    let csp = response.headers()["content-security-policy"].to_str().unwrap();
    assert!(csp.contains("script-src rmlx.example/qbit/ 'unsafe-inline'"), "{csp}");
    assert!(
        csp.contains("connect-src rmlx.example/qbit/;") && csp.contains("form-action rmlx.example/qbit/;"),
        "{csp}"
    );
    assert!(!csp.contains("'self' "), "{csp}");
    assert_eq!(response.headers()["cross-origin-opener-policy"], "same-origin");
    assert_eq!(response.headers()["x-frame-options"], "SAMEORIGIN");
}
