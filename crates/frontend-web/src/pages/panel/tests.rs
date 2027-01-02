//! Tests the panel's role checks, masked secrets, port checks, user management, deletion limits, log access and
//! all that a normal user is refused.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use rmlx_engine::stats::{Sample, Sampler};
use rmlx_types::{Destination, EngineHint, Surface};
use serde_json::{Value, json};

use crate::api::testing::{harness, harness_with_plugins};
use crate::auth::{csrf, session};
use crate::testing::{Harness, OWNER};

const SUDO: i64 = 102;
const USER: i64 = 103;

struct Browser<'a> {
    h: &'a Harness,
    cookie: String,
    csrf: String,
}

impl<'a> Browser<'a> {
    async fn open(h: &'a Harness, telegram: i64) -> Self {
        let actor = h.actor(telegram, Surface::Web).await;
        let new = h.web.core.open_session(actor.user, "test").await.unwrap();
        Self { h, cookie: format!("{}={}", session::COOKIE, new.cookie), csrf: new.csrf }
    }

    async fn call(&self, method: &str, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
        let request = Request::builder()
            .method(method)
            .uri(uri)
            .header("cookie", &self.cookie)
            .header(csrf::HEADER, &self.csrf)
            .header("content-type", "application/json")
            .body(body.map_or_else(Body::empty, |b| Body::from(b.to_string())))
            .unwrap();
        let response = self.h.send(request).await;
        let status = response.status();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }
}

fn find<'a>(groups: &'a Value, key: &str) -> &'a Value {
    let fields = groups.as_array().unwrap().iter().flat_map(|g| g["fields"].as_array().unwrap());
    fields.into_iter().find(|f| f["key"] == key).unwrap_or_else(|| panic!("no {key}"))
}

#[tokio::test]
async fn settings_change_by_role_and_a_secret_never_comes_back() {
    let h = Harness::new("SUDO_USERS = [102]").await;
    let (owner, sudo) = (Browser::open(&h, OWNER).await, Browser::open(&h, SUDO).await);
    owner.call("POST", "/panel/users", Some(json!({ "action": "allow_web", "telegram": USER }))).await;
    let user = Browser::open(&h, USER).await;

    let secret = json!({ "value": "correct horse battery" });
    let (status, _) = owner.call("PUT", "/panel/settings/bot/WEB_ACCESS_PASSWORD", Some(secret.clone())).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = owner.call("GET", "/panel/settings/bot", None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "a new password ends the owner's sessions");
    let owner = Browser::open(&h, OWNER).await;
    let (_, groups) = owner.call("GET", "/panel/settings/bot", None).await;
    assert!(!groups.to_string().contains("correct horse") && find(&groups, "WEB_ACCESS_PASSWORD")["edit"] == true);
    assert!(!groups.to_string().contains("123456:test-token"));

    assert_eq!(
        (&find(&groups, "WEB_ACCESS_PASSWORD")["own"], &find(&groups, "QUEUE_ALL")["own"]),
        (&json!(true), &json!(false))
    );
    let (_, groups) = sudo.call("GET", "/panel/settings/bot", None).await;
    assert_eq!(find(&groups, "WEB_ACCESS_PASSWORD")["edit"], false);
    let (status, _) = sudo.call("PUT", "/panel/settings/bot/WEB_ACCESS_PASSWORD", Some(secret)).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(user.call("GET", "/panel/settings/bot", None).await.0, StatusCode::FORBIDDEN);
    assert_eq!(user.call("GET", "/panel/log", None).await.0, StatusCode::FORBIDDEN);
    assert_eq!(user.call("POST", "/panel/restart", None).await.0, StatusCode::FORBIDDEN);
    assert!(!h.web.host.restart.is_cancelled());
    let (status, _) = owner.call("PUT", "/panel/settings/bot/QUEUE_ALL", Some(json!({}))).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn a_users_page_hides_the_bots_private_values_behind_a_write_only_field() {
    let h = Harness::new("MEGA_EMAIL = \"bot@mail.test\"\nLEECH_PREFIX = \"@shown\"").await;
    let owner = Browser::open(&h, OWNER).await;
    let (_, groups) = owner.call("GET", "/panel/settings/user", None).await;
    let mail = find(&groups, "MEGA_EMAIL");
    assert!(mail["secret"] == true && mail["own"] == false && !groups.to_string().contains("mail.test"), "{mail}");
    assert_eq!(
        (&find(&groups, "LEECH_PREFIX")["value"], &find(&groups, "LEECH_PREFIX")["secret"]),
        (&json!("@shown"), &json!(false))
    );
    let own = json!({ "value": "me@mine.test" });
    assert_eq!(owner.call("PUT", "/panel/settings/user/MEGA_EMAIL", Some(own)).await.0, StatusCode::NO_CONTENT);
    let (_, groups) = owner.call("GET", "/panel/settings/user", None).await;
    assert_eq!(find(&groups, "MEGA_EMAIL")["value"], "me@mine.test");
}

#[tokio::test]
async fn a_port_in_use_is_refused_and_a_free_one_is_kept() {
    let h = Harness::new("").await;
    let owner = Browser::open(&h, OWNER).await;
    let taken = tokio::net::TcpListener::bind("0.0.0.0:0").await.unwrap();
    let port = taken.local_addr().unwrap().port();
    let body = Some(json!({ "value": port }));
    assert_eq!(owner.call("PUT", "/panel/settings/bot/PORT", body.clone()).await.0, StatusCode::BAD_REQUEST);
    drop(taken);
    assert_eq!(owner.call("PUT", "/panel/settings/bot/PORT", body).await.0, StatusCode::NO_CONTENT);
    let (_, groups) = owner.call("GET", "/panel/settings/bot", None).await;
    assert_eq!((&find(&groups, "PORT")["value"], &find(&groups, "PORT")["restart"]), (&json!(port), &json!(true)));
}

#[tokio::test]
async fn people_are_managed_and_a_refused_caller_changes_nothing() {
    let h = Harness::new("SUDO_USERS = [102]").await;
    let (owner, sudo) = (Browser::open(&h, OWNER).await, Browser::open(&h, SUDO).await);
    let change = |action: &str, id: i64| Some(json!({ "action": action, "telegram": id }));
    assert_eq!(sudo.call("POST", "/panel/users", change("add_sudo", 777)).await.0, StatusCode::FORBIDDEN);
    assert_eq!(owner.call("POST", "/panel/users", change("add_sudo", 777)).await.0, StatusCode::NO_CONTENT);
    assert_eq!(sudo.call("POST", "/panel/users", change("block", OWNER)).await.0, StatusCode::FORBIDDEN);
    assert_eq!(owner.call("POST", "/panel/users", change("allow", -100_123)).await.0, StatusCode::NO_CONTENT);
    assert_eq!(owner.call("POST", "/panel/users", change("block", -100_123)).await.0, StatusCode::BAD_REQUEST);
    let (_, all) = owner.call("GET", "/panel/users", None).await;
    assert!(all["users"].as_array().unwrap().iter().any(|u| u["telegram"] == 777 && u["role"] == "Sudo"));
    assert_eq!(all["chats"][0]["chat"], -100_123);
}

#[tokio::test]
async fn a_whole_remote_is_never_deleted() {
    let h = Harness::new("").await;
    let owner = Browser::open(&h, OWNER).await;
    for (place, at) in
        [("rclone", "main:"), ("rclone", "mrcc:main:/"), ("rclone", ""), ("drive", ""), ("drive", "mtp:")]
    {
        let (status, said) = owner.call("POST", "/panel/cloud/delete", Some(json!({ "place": place, "at": at }))).await;
        assert_eq!((status, &said["error"]), (StatusCode::BAD_REQUEST, &json!("Choose a file or a folder.")), "{at}");
    }
    let (status, said) = owner.call("POST", "/panel/cloud/delete", Some(json!({ "link": "main:" }))).await;
    assert_eq!((status, &said["error"]), (StatusCode::BAD_REQUEST, &json!("Choose a file or a folder.")));
}

#[tokio::test]
async fn only_sudo_sees_the_system_and_the_log_ends_whole() {
    let mut h = Harness::new("SUDO_USERS = [102]").await;
    h.web.host.sampler = Some(std::sync::Arc::new(Sampler::fixed(Sample { cpu: 12.5, ..Sample::default() })));
    let sudo = Browser::open(&h, SUDO).await;
    assert_eq!(sudo.call("GET", "/panel/stats", None).await.1["system"]["cpu"], 12.5);
    let owner = Browser::open(&h, OWNER).await;
    owner.call("POST", "/panel/users", Some(json!({ "action": "allow_web", "telegram": USER }))).await;
    let user = Browser::open(&h, USER).await;
    let (status, stats) = user.call("GET", "/panel/stats", None).await;
    assert_eq!((status, stats.get("system")), (StatusCode::OK, None));
    assert_eq!(super::tail(b"first\nsecond\nthird\n", 9), b"third\n");
    assert_eq!(super::tail(b"short", 9), b"short");
}

#[tokio::test]
async fn telegram_needs_a_connection() {
    let h = Harness::new("").await;
    let owner = Browser::open(&h, OWNER).await;
    for form in ["link=https://e.com/a.bin&to=telegram", "link=https://t.me/c/1/5&to=pc", "link=nonsense&to=pc"] {
        assert_eq!(self::form(&owner, "/tasks", form).await, StatusCode::BAD_REQUEST, "{form}");
    }
}

async fn form(browser: &Browser<'_>, uri: &str, form: &str) -> StatusCode {
    let request = Request::post(uri)
        .header("cookie", &browser.cookie)
        .header(csrf::HEADER, &browser.csrf)
        .header("content-type", "application/x-www-form-urlencoded")
        .body(Body::from(form.to_owned()))
        .unwrap();
    browser.h.send(request).await.status()
}

async fn added(
    h: &Harness,
    browser: &Browser<'_>,
    link: &str,
) -> (StatusCode, Option<rmlx_engine::core::tasks::TaskInfo>) {
    let status = form(browser, "/tasks", link).await;
    let actor = h.actor(OWNER, Surface::Web).await;
    (status, h.web.core.list(&actor, None, true).await.unwrap().pop())
}

#[tokio::test]
async fn the_tasks_page_goes_round_a_switched_off_service() {
    let video = "link=https://youtu.be/x&to=cloud";
    for (config, dest) in [
        ("DISABLE_YTDLP = true", Destination::Rclone { path: None }),
        ("DISABLE_YTDLP = true\nDISABLE_RCLONE = true", Destination::GDrive { id: None, index: None }),
    ] {
        let h = harness(config).await;
        let (status, task) = added(&h, &Browser::open(&h, OWNER).await, video).await;
        let task = task.unwrap();
        assert_eq!((status, task.dest, task.engine), (StatusCode::CREATED, dest, EngineHint::Auto), "{config}");
    }
    for (config, offered) in [("", true), ("DISABLE_MEGA = true", false)] {
        let h = harness(config).await;
        let owner = Browser::open(&h, OWNER).await;
        let request = Request::get("/tasks").header("cookie", &owner.cookie).body(Body::empty()).unwrap();
        let page = h.send(request).await.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(String::from_utf8_lossy(&page).contains(r#""mega":true"#), offered, "{config}");
    }
}

#[tokio::test]
async fn the_tasks_page_obeys_a_category_or_says_why_not() {
    let h = harness("GDRIVE_ID = \"0AbCdEfGhIjKlMnOpQr\"").await;
    let owner = Browser::open(&h, OWNER).await;
    let (status, task) = added(&h, &owner, "link=https://example.com/a.bin&to=cloud&flags=-gc%20Root").await;
    let root = Destination::GDrive { id: Some("0AbCdEfGhIjKlMnOpQr".into()), index: None };
    assert_eq!((status, task.unwrap().dest), (StatusCode::CREATED, root));
    for refused in ["to=cloud&flags=-gc%20Films", "to=mega&flags=-gc%20Root"] {
        let status = form(&owner, "/tasks", &format!("link=https://example.com/b.bin&{refused}")).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
    }
}

#[tokio::test]
async fn a_normal_user_reaches_nothing_of_the_admin_side() {
    let h = harness_with_plugins("").await;
    let owner = Browser::open(&h, OWNER).await;
    owner.call("POST", "/panel/users", Some(json!({ "action": "allow_web", "telegram": USER }))).await;
    let user = Browser::open(&h, USER).await;
    let (owners, task) = added(&h, &owner, "link=https://example.com/a.bin&to=mega").await;
    assert_eq!(owners, StatusCode::CREATED);
    let id = task.unwrap().id;

    for page in ["/bot", "/users", "/plugins"] {
        assert_eq!(owner.call("GET", page, None).await.0, StatusCode::OK, "{page}");
        assert_eq!(user.call("GET", page, None).await.0, StatusCode::SEE_OTHER, "{page}");
    }
    let act = |action: &str| Some(json!({ "name": "fixture", "action": action }));
    let person = |action: &str| Some(json!({ "action": action, "telegram": 777 }));
    let mut calls = vec![
        ("GET", "/panel/users", None),
        ("GET", "/panel/settings/bot", None),
        ("PUT", "/panel/settings/bot/QUEUE_ALL", Some(json!({ "value": 2 }))),
        ("PUT", "/panel/settings/bot/PORT", Some(json!({ "value": 0 }))),
        ("PUT", "/panel/files/bot/cookies.txt", None),
        ("DELETE", "/panel/files/bot/cookies.txt", None),
        ("GET", "/panel/plugins", None),
        ("GET", "/panel/plugins/market", None),
        ("POST", "/panel/plugins", Some(json!({ "from": "github", "source": "someone/fixture" }))),
        ("POST", "/panel/plugins/file", None),
        ("POST", "/panel/plugins/fixture/settings", None),
        ("PUT", "/panel/plugins/fixture/settings", Some(json!({ "key": "token", "value": "x" }))),
        ("GET", "/panel/log", None),
        ("GET", "/panel/audit", None),
        ("GET", "/panel/update", None),
        ("POST", "/panel/update", Some(json!({ "version": "9.9.9" }))),
        ("POST", "/panel/restart", None),
        ("GET", "/panel/feeds?all=true", None),
        ("POST", "/panel/feeds/scheduler", Some(json!({ "on": false }))),
        ("POST", "/tasks/cancel/all", None),
    ];
    calls.extend(
        ["card", "approve", "enable", "disable", "update", "uninstall"].map(|a| ("POST", "/panel/plugins/act", act(a))),
    );
    calls.extend(
        ["allow", "disallow", "allow_web", "disallow_web", "add_sudo", "remove_sudo", "block", "unblock"]
            .map(|a| ("POST", "/panel/users", person(a))),
    );
    calls.push(("POST", "/panel/users", Some(json!({ "action": "allow", "telegram": -100_123 }))));
    for (method, uri, body) in calls {
        let (status, said) = user.call(method, uri, body.clone()).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{method} {uri} {body:?}: {said}");
    }
    for uri in ["/tasks/cancel", "/tasks/force"] {
        assert_eq!(form(&user, uri, &format!("id={}", id.0)).await, StatusCode::FORBIDDEN, "{uri}");
    }
    assert!(h.web.core.task(id).is_some(), "the owner's task still runs");
    assert!(!h.web.host.restart.is_cancelled());
}
