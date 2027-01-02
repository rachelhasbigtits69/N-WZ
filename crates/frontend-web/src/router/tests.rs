//! Tests a hand-written table of who may reach every HTTP route, failing when a route has no row.

use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use rmlx_engine::access::secret;
use rmlx_testkit::FakeDaemonUi;
use rmlx_types::{Actor, Role, Secret, TokenScope, Upstream};
use serde_json::json;

use crate::api::testing::{call as api_call, harness_with_plugins, token, user};
use crate::auth::{csrf, init_data, session};
use crate::testing::{Harness, OWNER, OWNER_INIT_DATA};

const SUDO: i64 = 102;
const USER: i64 = 103;

#[derive(Clone, Copy)]
enum Guard {
    Public,
    Capability,
    LoginPost,
    Session,
    SessionCsrf,
    Mcp,
    Daemon,
    Selector,
    Api(TokenScope, Role),
    Events,
}

const ROUTES: &[(&str, &str, &str, Guard)] = &[
    ("GET", "/health", "/health", Guard::Public),
    ("GET", "/assets/{*path}", "/assets/theme.css", Guard::Public),
    ("GET", "/", "/", Guard::Public),
    ("GET", "/login", "/login", Guard::Public),
    ("GET", "/login/{link}", "/login/AAAAAAAAAAAAAAAAAAAAAA", Guard::Public),
    ("POST", "/login/{link}", "/login/AAAAAAAAAAAAAAAAAAAAAA", Guard::LoginPost),
    ("POST", "/login/password", "/login/password", Guard::LoginPost),
    ("POST", "/login/telegram", "/login/telegram", Guard::LoginPost),
    ("POST", "/logout", "/logout", Guard::SessionCsrf),
    ("GET", "/tasks", "/tasks", Guard::Session),
    ("POST", "/tasks", "/tasks", Guard::SessionCsrf),
    ("GET", "/tasks/list", "/tasks/list", Guard::Session),
    ("POST", "/tasks/cancel", "/tasks/cancel", Guard::SessionCsrf),
    ("GET", "/tasks/prompts", "/tasks/prompts", Guard::Session),
    ("POST", "/tasks/file", "/tasks/file?name=a.bin&to=pc", Guard::SessionCsrf),
    ("POST", "/tasks/force", "/tasks/force", Guard::SessionCsrf),
    ("POST", "/tasks/answer", "/tasks/answer", Guard::SessionCsrf),
    ("POST", "/tasks/select", "/tasks/select", Guard::SessionCsrf),
    ("GET", "/search", "/search", Guard::Session),
    ("GET", "/cloud", "/cloud", Guard::Session),
    ("GET", "/feeds", "/feeds", Guard::Session),
    ("GET", "/settings", "/settings", Guard::Session),
    ("GET", "/bot", "/bot", Guard::Session),
    ("GET", "/users", "/users", Guard::Session),
    ("GET", "/plugins", "/plugins", Guard::Session),
    ("GET", "/system", "/system", Guard::Session),
    ("GET", "/panel/me", "/panel/me", Guard::Session),
    ("GET", "/panel/stats", "/panel/stats", Guard::Session),
    ("GET", "/panel/log", "/panel/log", Guard::Session),
    ("GET", "/panel/audit", "/panel/audit", Guard::Session),
    ("GET", "/panel/update", "/panel/update", Guard::Session),
    ("GET", "/panel/settings/user", "/panel/settings/user", Guard::Session),
    ("GET", "/panel/settings/bot", "/panel/settings/bot", Guard::Session),
    ("GET", "/panel/users", "/panel/users", Guard::Session),
    ("GET", "/panel/feeds", "/panel/feeds", Guard::Session),
    ("GET", "/panel/search/sites", "/panel/search/sites", Guard::Session),
    ("GET", "/panel/plugins", "/panel/plugins", Guard::Session),
    ("GET", "/panel/plugins/market", "/panel/plugins/market", Guard::Session),
    ("POST", "/panel/restart", "/panel/restart", Guard::SessionCsrf),
    ("POST", "/panel/update", "/panel/update", Guard::SessionCsrf),
    ("PUT", "/panel/settings/user/{key}", "/panel/settings/user/DEFAULT_LANG", Guard::SessionCsrf),
    ("PUT", "/panel/settings/bot/{key}", "/panel/settings/bot/QUEUE_ALL", Guard::SessionCsrf),
    ("PUT", "/panel/files/user/{name}", "/panel/files/user/THUMBNAIL", Guard::SessionCsrf),
    ("DELETE", "/panel/files/user/{name}", "/panel/files/user/THUMBNAIL", Guard::SessionCsrf),
    ("PUT", "/panel/files/bot/{name}", "/panel/files/bot/cookies.txt", Guard::SessionCsrf),
    ("DELETE", "/panel/files/bot/{name}", "/panel/files/bot/cookies.txt", Guard::SessionCsrf),
    ("POST", "/panel/reset", "/panel/reset", Guard::SessionCsrf),
    ("POST", "/panel/export", "/panel/export", Guard::SessionCsrf),
    ("POST", "/panel/import", "/panel/import", Guard::SessionCsrf),
    ("POST", "/panel/users", "/panel/users", Guard::SessionCsrf),
    ("POST", "/panel/feeds", "/panel/feeds", Guard::SessionCsrf),
    ("POST", "/panel/feeds/change", "/panel/feeds/change", Guard::SessionCsrf),
    ("POST", "/panel/feeds/edit", "/panel/feeds/edit", Guard::SessionCsrf),
    ("POST", "/panel/feeds/items", "/panel/feeds/items", Guard::SessionCsrf),
    ("POST", "/panel/feeds/scheduler", "/panel/feeds/scheduler", Guard::SessionCsrf),
    ("POST", "/panel/search", "/panel/search", Guard::SessionCsrf),
    ("POST", "/panel/cloud/browse", "/panel/cloud/browse", Guard::SessionCsrf),
    ("POST", "/panel/cloud/find", "/panel/cloud/find", Guard::SessionCsrf),
    ("POST", "/panel/cloud/count", "/panel/cloud/count", Guard::SessionCsrf),
    ("POST", "/panel/cloud/delete", "/panel/cloud/delete", Guard::SessionCsrf),
    ("POST", "/panel/plugins", "/panel/plugins", Guard::SessionCsrf),
    ("POST", "/panel/plugins/file", "/panel/plugins/file", Guard::SessionCsrf),
    ("POST", "/panel/plugins/act", "/panel/plugins/act", Guard::SessionCsrf),
    ("POST", "/panel/plugins/{name}/settings", "/panel/plugins/echo/settings", Guard::SessionCsrf),
    ("PUT", "/panel/plugins/{name}/settings", "/panel/plugins/echo/settings", Guard::SessionCsrf),
    ("GET", "/account", "/account", Guard::Session),
    ("POST", "/account/sessions/end", "/account/sessions/end", Guard::SessionCsrf),
    ("POST", "/account/tokens", "/account/tokens", Guard::SessionCsrf),
    ("POST", "/account/tokens/revoke", "/account/tokens/revoke", Guard::SessionCsrf),
    ("GET", "/app/files", "/app/files", Guard::Public),
    ("GET", "/app/files/torrent", "/app/files/torrent?prompt=1&mode=get", Guard::Selector),
    ("POST", "/app/files/torrent", "/app/files/torrent?prompt=1&mode=selection", Guard::Selector),
    ("GET", "/stream/{token}", "/stream/AAAAAAAAAAAAAAAAAAAAAA", Guard::Capability),
    ("HEAD", "/stream/{token}", "/stream/AAAAAAAAAAAAAAAAAAAAAA", Guard::Capability),
    ("GET", "/dl/{token}", "/dl/AAAAAAAAAAAAAAAAAAAAAA", Guard::Capability),
    ("HEAD", "/dl/{token}", "/dl/AAAAAAAAAAAAAAAAAAAAAA", Guard::Capability),
    ("GET", "/api/stream/{token}", "/api/stream/AAAAAAAAAAAAAAAAAAAAAA", Guard::Capability),
    ("GET", "/api/tracks/{token}", "/api/tracks/AAAAAAAAAAAAAAAAAAAAAA", Guard::Capability),
    ("GET", "/subs/{token}/{track}", "/subs/AAAAAAAAAAAAAAAAAAAAAA/0", Guard::Capability),
    ("GET", "/poster/{token}", "/poster/AAAAAAAAAAAAAAAAAAAAAA", Guard::Capability),
    ("GET", "/m3u/{token}", "/m3u/AAAAAAAAAAAAAAAAAAAAAA", Guard::Capability),
    ("GET", "/api/playlist/{token}", "/api/playlist/AAAAAAAAAAAAAAAAAAAAAA", Guard::Capability),
    ("GET", "/api/merge/{token}", "/api/merge/AAAAAAAAAAAAAAAAAAAAAA", Guard::Capability),
    ("GET", "/xstrm/{token}", "/xstrm/AAAAAAAAAAAAAAAAAAAAAA", Guard::Public),
    ("GET", "/playlist/{token}", "/playlist/AAAAAAAAAAAAAAAAAAAAAA", Guard::Public),
    ("GET", "/qbit", "/qbit", Guard::Daemon),
    ("GET", "/qbit/", "/qbit/", Guard::Daemon),
    ("GET", "/qbit/{*path}", "/qbit/api/v2/app/version", Guard::Daemon),
    ("GET", "/nzb", "/nzb", Guard::Daemon),
    ("GET", "/nzb/", "/nzb/", Guard::Daemon),
    ("GET", "/nzb/{*path}", "/nzb/api/v2/app/version", Guard::Daemon),
    ("GET", "/ai", "/ai", Guard::Mcp),
    ("POST", "/ai/turn", "/ai/turn", Guard::Mcp),
    ("GET", "/ai/turn/{id}", "/ai/turn/1", Guard::Mcp),
    ("POST", "/ai/confirm/{id}", "/ai/confirm/1", Guard::Mcp),
    ("POST", "/mcp", "/mcp", Guard::Mcp),
    ("GET", "/api/v1/tasks", "/api/v1/tasks", Guard::Api(TokenScope::Read, Role::User)),
    ("POST", "/api/v1/tasks", "/api/v1/tasks", Guard::Api(TokenScope::Tasks, Role::User)),
    ("DELETE", "/api/v1/tasks/{id}", "/api/v1/tasks/999", Guard::Api(TokenScope::Tasks, Role::User)),
    ("POST", "/api/v1/tasks/{id}/force", "/api/v1/tasks/1/force", Guard::Api(TokenScope::Tasks, Role::Sudo)),
    ("POST", "/api/v1/prompts/{id}", "/api/v1/prompts/1", Guard::Api(TokenScope::Tasks, Role::User)),
    ("GET", "/api/v1/settings/user", "/api/v1/settings/user", Guard::Api(TokenScope::Read, Role::User)),
    (
        "GET",
        "/api/v1/settings/user/{key}",
        "/api/v1/settings/user/DEFAULT_LANG",
        Guard::Api(TokenScope::Read, Role::User),
    ),
    (
        "PUT",
        "/api/v1/settings/user/{key}",
        "/api/v1/settings/user/DEFAULT_LANG",
        Guard::Api(TokenScope::Settings, Role::User),
    ),
    ("GET", "/api/v1/settings/bot", "/api/v1/settings/bot", Guard::Api(TokenScope::Admin, Role::Sudo)),
    ("GET", "/api/v1/settings/bot/{key}", "/api/v1/settings/bot/QUEUE_ALL", Guard::Api(TokenScope::Admin, Role::Sudo)),
    ("PUT", "/api/v1/settings/bot/{key}", "/api/v1/settings/bot/QUEUE_ALL", Guard::Api(TokenScope::Admin, Role::Sudo)),
    ("GET", "/api/v1/plugins", "/api/v1/plugins", Guard::Api(TokenScope::Admin, Role::Sudo)),
    ("POST", "/api/v1/plugins", "/api/v1/plugins", Guard::Api(TokenScope::Admin, Role::Sudo)),
    (
        "GET",
        "/api/v1/plugins/marketplace",
        "/api/v1/plugins/marketplace?refresh=true",
        Guard::Api(TokenScope::Admin, Role::Sudo),
    ),
    ("DELETE", "/api/v1/plugins/{name}", "/api/v1/plugins/fixture", Guard::Api(TokenScope::Admin, Role::Owner)),
    ("GET", "/api/v1/plugins/{name}/card", "/api/v1/plugins/fixture/card", Guard::Api(TokenScope::Admin, Role::Owner)),
    (
        "POST",
        "/api/v1/plugins/{name}/approve",
        "/api/v1/plugins/fixture/approve",
        Guard::Api(TokenScope::Admin, Role::Owner),
    ),
    (
        "POST",
        "/api/v1/plugins/{name}/enable",
        "/api/v1/plugins/fixture/enable",
        Guard::Api(TokenScope::Admin, Role::Owner),
    ),
    (
        "POST",
        "/api/v1/plugins/{name}/disable",
        "/api/v1/plugins/fixture/disable",
        Guard::Api(TokenScope::Admin, Role::Owner),
    ),
    (
        "POST",
        "/api/v1/plugins/{name}/update",
        "/api/v1/plugins/fixture/update",
        Guard::Api(TokenScope::Admin, Role::Owner),
    ),
    (
        "GET",
        "/api/v1/plugins/{name}/settings",
        "/api/v1/plugins/fixture/settings",
        Guard::Api(TokenScope::Admin, Role::Owner),
    ),
    (
        "PUT",
        "/api/v1/plugins/{name}/settings/{key}",
        "/api/v1/plugins/fixture/settings/token",
        Guard::Api(TokenScope::Admin, Role::Owner),
    ),
    ("GET", "/api/v1/audit", "/api/v1/audit?count=10", Guard::Api(TokenScope::Admin, Role::Owner)),
    ("GET", "/api/v1/events", "/api/v1/events", Guard::Events),
    ("POST", "/tasks/cancel/all", "/tasks/cancel/all", Guard::SessionCsrf),
];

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

fn reached(status: StatusCode) -> bool {
    !matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN | StatusCode::NOT_FOUND)
}

fn admitted(status: StatusCode, uri: &str) -> bool {
    reached(status) || (status == StatusCode::NOT_FOUND && matches!(uri, "/api/v1/tasks/999" | "/api/v1/prompts/1"))
}

fn mismatch(bad: &mut Vec<String>, method: &str, uri: &str, caller: &str, got: StatusCode, expected: &str) {
    bad.push(format!("{method} {uri} {caller}: got {got}, expected {expected}"));
}

fn body(method: &str, uri: &str) -> Option<(&'static str, String)> {
    let form = "application/x-www-form-urlencoded";
    Some(match (method, uri) {
        ("POST", "/api/v1/tasks") => {
            ("application/json", json!({"link": "https://example.com/a.bin", "args": ""}).to_string())
        }
        ("POST", "/api/v1/prompts/1") => ("application/json", json!({"Chosen": 0}).to_string()),
        ("PUT", "/api/v1/settings/user/DEFAULT_LANG") => ("application/json", json!({"value": null}).to_string()),
        ("PUT", "/api/v1/settings/bot/QUEUE_ALL") => ("application/json", json!({"value": 2}).to_string()),
        ("POST", "/api/v1/plugins") => {
            ("application/json", json!({"from": "github", "source": "someone/fixture"}).to_string())
        }
        ("PUT", "/api/v1/plugins/fixture/settings/token") => ("application/json", json!({"value": "x"}).to_string()),
        ("POST", "/login/password") => (form, "password=x".into()),
        ("POST", "/login/telegram") => (form, String::new()),
        _ => return None,
    })
}

fn csrf_form(uri: &str, victim: &str, spare: &str) -> String {
    match uri {
        "/account/sessions/end" => format!("hash={victim}"),
        "/account/tokens" => "name=t&scope=read&days=".into(),
        "/tasks" => "link=https://example.com/a.bin&to=cloud".into(),
        "/tasks/cancel" | "/tasks/force" | "/tasks/select" => "id=999".into(),
        "/tasks/answer" => "id=999&option=0".into(),
        "/account/tokens/revoke" => format!("id={spare}"),
        _ => String::new(),
    }
}

struct Session {
    header: String,
    cookie: String,
    csrf: String,
}

async fn open(h: &Harness, actor: &Actor) -> Session {
    let new = h.web.core.open_session(actor.user, "test").await.unwrap();
    Session { header: format!("{}={}", session::COOKIE, new.cookie), cookie: new.cookie, csrf: new.csrf }
}

async fn surface(config: &str) -> Harness {
    let mut h = harness_with_plugins(config).await;
    h.web.daemons = vec![Arc::new(FakeDaemonUi {
        name: "qbit".into(),
        upstream: Upstream {
            addr: SocketAddr::from(([127, 0, 0, 1], 1)),
            headers: vec![("cookie".into(), Secret::new("SID=daemon"))],
        },
    })];
    h
}

async fn call(
    h: &Harness,
    method: &str,
    uri: &str,
    headers: &[(&'static str, String)],
    body: Option<(&'static str, String)>,
) -> StatusCode {
    let mut builder = Request::builder().method(method).uri(uri);
    for (name, value) in headers {
        builder = builder.header(*name, value.clone());
    }
    let request = match body {
        Some((kind, text)) => builder.header(header::CONTENT_TYPE, kind).body(Body::from(text)).unwrap(),
        None => builder.body(Body::empty()).unwrap(),
    };
    h.send(request).await.status()
}

fn scanned() -> Result<Vec<String>, String> {
    let root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/src"));
    let mut out = Vec::new();
    walk(root, root, &mut out)?;
    Ok(out)
}

fn walk(dir: &Path, root: &Path, out: &mut Vec<String>) -> Result<(), String> {
    for entry in fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))? {
        let path = entry.map_err(|e| e.to_string())?.path();
        if path.is_dir() {
            if path.file_name().is_some_and(|name| name != "tests") {
                walk(&path, root, out)?;
            }
        } else if path.extension().is_some_and(|ext| ext == "rs")
            && path.file_name().is_some_and(|name| name != "tests.rs")
        {
            scan_file(&path, root, out)?;
        }
    }
    Ok(())
}

fn scan_file(path: &Path, root: &Path, out: &mut Vec<String>) -> Result<(), String> {
    let text = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let code: String = text.lines().take_while(|line| line.trim() != "mod tests {").collect();
    let api = path.starts_with(root.join("api"));
    let mut rest = code.as_str();
    while let Some(at) = rest.find(".route(") {
        let after = &rest[at + ".route(".len()..];
        let route =
            after.strip_prefix('"').ok_or_else(|| format!("{}: a .route( path is not a literal", path.display()))?;
        let end = route.find('"').ok_or_else(|| format!("{}: a .route( path has no closing quote", path.display()))?;
        out.push(if api { format!("/api/v1{}", &route[..end]) } else { route[..end].to_owned() });
        rest = &route[end + 1..];
    }
    Ok(())
}

#[test]
fn every_route_has_a_row() {
    let scanned = scanned().unwrap();
    let scanned: BTreeSet<&str> = scanned.iter().map(String::as_str).collect();
    let table: BTreeSet<&str> = ROUTES.iter().map(|row| row.1).collect();
    let unlisted: Vec<&str> = scanned.difference(&table).copied().collect();
    let unscanned: Vec<&str> = table.difference(&scanned).copied().collect();
    assert!(
        unlisted.is_empty() && unscanned.is_empty(),
        "routes with no row: {unlisted:?}; rows with no route: {unscanned:?}"
    );
}

#[tokio::test]
async fn each_route_admits_only_its_callers() {
    let h = surface("SUDO_USERS = [102]\nDAEMON_WEB_UI = true").await;
    let (owner_actor, sudo_actor, user_actor) = (user(&h, OWNER).await, user(&h, SUDO).await, user(&h, USER).await);
    let (owner, sudo, member) =
        (open(&h, &owner_actor).await, open(&h, &sudo_actor).await, open(&h, &user_actor).await);
    let spent = open(&h, &owner_actor).await;
    let victim_hash = secret::hash(&open(&h, &owner_actor).await.cookie);
    let spare = h.web.core.create_token(&owner_actor, TokenScope::Read, "spare", None).await.unwrap().record.id;
    let mut owner_tokens = HashMap::new();
    for scope in [TokenScope::Read, TokenScope::Tasks, TokenScope::Settings, TokenScope::Admin] {
        owner_tokens.insert(scope, token(&h, &owner_actor, scope).await);
    }
    let (user_admin, sudo_admin) =
        (token(&h, &user_actor, TokenScope::Admin).await, token(&h, &sudo_actor, TokenScope::Admin).await);
    let owner_admin = owner_tokens[&TokenScope::Admin].clone();
    let (status, task) = api_call(
        &h,
        &user_admin,
        "POST",
        "/api/v1/tasks",
        Some(json!({"link": "https://example.com/a.bin", "args": ""})),
    )
    .await;
    assert_eq!((status, task), (StatusCode::CREATED, json!({"id": 1})));
    let init = [(init_data::HEADER, OWNER_INIT_DATA.to_owned())];
    let off = surface("SUDO_USERS = [102]").await;
    let off_owner = open(&off, &user(&off, OWNER).await).await;

    let mut bad = Vec::new();
    for &(method, _path, uri, guard) in ROUTES {
        match guard {
            Guard::Public => {
                let got = call(&h, method, uri, &[], None).await;
                if !reached(got) {
                    mismatch(&mut bad, method, uri, "anonymous", got, "reached");
                }
            }
            Guard::Capability => {
                let got = call(&h, method, uri, &[], None).await;
                if got != StatusCode::NOT_FOUND {
                    mismatch(&mut bad, method, uri, "anonymous", got, "404 for an unknown link");
                }
                let got = call(&h, method, uri, &[("cookie", owner.header.clone())], None).await;
                if got != StatusCode::NOT_FOUND {
                    mismatch(&mut bad, method, uri, "owner cookie", got, "404: a cookie proves nothing here");
                }
            }
            Guard::LoginPost => {
                let got = call(&h, method, uri, &[("sec-fetch-site", "cross-site".into())], body(method, uri)).await;
                if got != StatusCode::FORBIDDEN {
                    mismatch(&mut bad, method, uri, "cross-site POST", got, "403");
                }
            }
            Guard::Session => {
                let got = call(&h, method, uri, &[], None).await;
                if got == StatusCode::OK {
                    mismatch(&mut bad, method, uri, "anonymous", got, "not 200");
                }
                let got = call(&h, method, uri, &[("cookie", owner.header.clone())], None).await;
                if got != StatusCode::OK {
                    mismatch(&mut bad, method, uri, "owner cookie", got, "200");
                }
                let got = call(&h, method, uri, &init, None).await;
                if got == StatusCode::OK {
                    mismatch(&mut bad, method, uri, "owner initData", got, "not 200");
                }
            }
            Guard::SessionCsrf => {
                let acting = if uri == "/logout" { &spent } else { &owner };
                let form = "application/x-www-form-urlencoded";
                let text = csrf_form(uri, &victim_hash, &spare);
                let got = call(&h, method, uri, &[], Some((form, text.clone()))).await;
                if !matches!(got, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) {
                    mismatch(&mut bad, method, uri, "anonymous", got, "401 or 403");
                }
                let got = call(&h, method, uri, &init, Some((form, text.clone()))).await;
                if got != StatusCode::UNAUTHORIZED {
                    mismatch(&mut bad, method, uri, "owner initData", got, "401");
                }
                let got = call(&h, method, uri, &[("cookie", acting.header.clone())], Some((form, text.clone()))).await;
                if got != StatusCode::FORBIDDEN {
                    mismatch(&mut bad, method, uri, "owner cookie without CSRF", got, "403");
                }
                let headers = [("cookie", acting.header.clone()), (csrf::HEADER, format!("{}0", acting.csrf))];
                let got = call(&h, method, uri, &headers, Some((form, text.clone()))).await;
                if got != StatusCode::FORBIDDEN {
                    mismatch(&mut bad, method, uri, "owner cookie with a wrong CSRF token", got, "403");
                }
                let headers = [
                    ("cookie", acting.header.clone()),
                    (csrf::HEADER, acting.csrf.clone()),
                    ("sec-fetch-site", "same-origin".into()),
                ];
                let got = call(&h, method, uri, &headers, Some((form, text))).await;
                if matches!(got, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) {
                    mismatch(&mut bad, method, uri, "owner cookie with CSRF", got, "reached");
                }
            }
            Guard::Daemon => {
                let got = call(&h, method, uri, &[], None).await;
                if got != StatusCode::UNAUTHORIZED {
                    mismatch(&mut bad, method, uri, "anonymous", got, "401");
                }
                let got = call(&h, method, uri, &init, None).await;
                if got != StatusCode::UNAUTHORIZED {
                    mismatch(&mut bad, method, uri, "owner initData", got, "401");
                }
                for (caller, whose) in [("user 103 cookie", &member), ("sudo 102 cookie", &sudo)] {
                    let got = call(&h, method, uri, &[("cookie", whose.header.clone())], None).await;
                    if got != StatusCode::FORBIDDEN {
                        mismatch(&mut bad, method, uri, caller, got, "403");
                    }
                }
                let got = call(&h, method, uri, &[("cookie", owner.header.clone())], None).await;
                if !reached(got) {
                    mismatch(&mut bad, method, uri, "owner cookie", got, "reached");
                }
                let got = call(&off, method, uri, &[("cookie", off_owner.header.clone())], None).await;
                if got != StatusCode::NOT_FOUND {
                    mismatch(&mut bad, method, uri, "owner cookie, DAEMON_WEB_UI off", got, "404");
                }
            }
            Guard::Selector => {
                let got = call(&h, method, uri, &[], None).await;
                if got != StatusCode::UNAUTHORIZED {
                    mismatch(&mut bad, method, uri, "anonymous", got, "401");
                }
                let got = call(&h, method, uri, &[("cookie", owner.header.clone())], None).await;
                if got != StatusCode::UNAUTHORIZED {
                    mismatch(&mut bad, method, uri, "owner cookie", got, "401: the route never reads a cookie");
                }
            }
            Guard::Api(scope, role) => {
                let got = call(&h, method, uri, &[], body(method, uri)).await;
                if got != StatusCode::UNAUTHORIZED {
                    mismatch(&mut bad, method, uri, "anonymous", got, "401");
                }
                let query = format!("{}{}token={owner_admin}", uri, if uri.contains('?') { '&' } else { '?' });
                let got = call(&h, method, &query, &[], body(method, uri)).await;
                if got != StatusCode::UNAUTHORIZED {
                    mismatch(&mut bad, method, uri, "owner token in the query", got, "401: a token is never a URL");
                }
                for have in [TokenScope::Read, TokenScope::Tasks, TokenScope::Settings, TokenScope::Admin] {
                    let caller = format!("owner {have:?} token");
                    let headers = [("authorization", format!("Bearer {}", owner_tokens[&have]))];
                    let got = call(&h, method, uri, &headers, body(method, uri)).await;
                    let (refused, why) = if !covered(have, scope) {
                        (true, "403: the scope does not cover the route")
                    } else if uri == "/api/v1/tasks/1/force" && have == TokenScope::Tasks {
                        (true, "403: another user's task needs the admin scope")
                    } else {
                        (false, "reached")
                    };
                    if refused {
                        if got != StatusCode::FORBIDDEN {
                            mismatch(&mut bad, method, uri, &caller, got, why);
                        }
                    } else if !admitted(got, uri) {
                        mismatch(&mut bad, method, uri, &caller, got, why);
                    }
                }
                for (caller, bearer, refused) in [
                    ("user 103 Admin token", &user_admin, role > Role::User),
                    ("sudo 102 Admin token", &sudo_admin, role == Role::Owner),
                ] {
                    let headers = [("authorization", format!("Bearer {bearer}"))];
                    let got = call(&h, method, uri, &headers, body(method, uri)).await;
                    if refused {
                        if got != StatusCode::FORBIDDEN {
                            mismatch(&mut bad, method, uri, caller, got, "403: the caller's role is too low");
                        }
                    } else if !admitted(got, uri) {
                        mismatch(&mut bad, method, uri, caller, got, "reached");
                    }
                }
            }
            Guard::Mcp => {
                let body = Some(("application/json", "{}".to_owned()));
                for (caller, headers) in [
                    ("anonymous", Vec::new()),
                    ("owner cookie", vec![("cookie", owner.header.clone())]),
                    ("owner Admin token", vec![("authorization", format!("Bearer {owner_admin}"))]),
                ] {
                    let got = call(&h, method, uri, &headers, body.clone()).await;
                    if got != StatusCode::NOT_FOUND {
                        mismatch(&mut bad, method, uri, caller, got, "404 while ENABLE_MCP is off");
                    }
                }
            }
            Guard::Events => {}
        }
    }
    assert!(bad.is_empty(), "the routes and the table disagree:\n{}", bad.join("\n"));
}
