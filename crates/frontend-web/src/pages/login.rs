//! Browser login and logout. `ways`: the page with every way to sign in, shown again after a failed one; `link`: GET
//! only shows the form, so link previewers can't spend it; `sign_in`: redeems the link; `password`: owner sign-in;
//! `telegram`: Login Widget sign-in; `logout`: ends the session. Every attempt is rate-counted before it is checked.

use std::sync::Arc;

use axum::Form;
use axum::Router;
use axum::extract::{Extension, Path, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use rmlx_engine::access::secret;
use rmlx_engine::core::CoreError;
use rmlx_types::OptionValue;
use serde::Deserialize;
use serde_json::json;

use crate::auth::password::{Attempts, Key};
use crate::auth::{Viewer, csrf, session, widget};
use crate::http::client_ip::ClientIp;
use crate::{error, state::Web};

const NEEDS_HTTPS: &str = "Browser login needs an https address: set BASE_URL to an https URL.";
const ASK: &str = "Send /weblogin to the bot in a private chat to get a sign-in link.";
const ASK_PASSWORD: &str = "Enter your web password, or send /weblogin to the bot.";
const SPENT: &str = "This sign-in link is wrong, used or expired. Send /weblogin again.";
const FORM: &str = "This link signs you in as Telegram user {user}. Go on only if you asked the bot for it.";
const WRONG: &str = "Wrong password.";
const TOO_MANY: &str = "Too many attempts. Wait a minute and try again.";

const CSP: &str = "default-src 'none'; script-src 'self' https://telegram.org; style-src 'self' 'unsafe-inline'; \
img-src 'self' data:; font-src 'self'; connect-src 'self' https://oauth.telegram.org; base-uri 'none'; \
form-action 'self'; frame-ancestors 'none'";

fn page(web: &Web, message: &str, link: Option<&str>) -> Response {
    super::site(&json!({ "name": &*web.name, "message": message, "link": link }))
}

fn ways(web: &Web, message: &str, failed: bool) -> Response {
    let mut response = super::site(&json!({
        "name": &*web.name,
        "message": message,
        "failed": failed,
        "bot_id": bot_id(web).filter(|_| web.core.base_url().is_some_and(|base| base.starts_with("https://"))),
        "password": password_set(web),
    }));
    response.headers_mut().insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static(CSP));
    response
}

pub(super) fn refused(path: &str, status: StatusCode, detail: &str) -> Response {
    no_store(error::respond(path, status, detail))
}

pub(super) fn no_store(mut response: Response) -> Response {
    response.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

fn redirect(location: &'static str, cookie: HeaderValue) -> Response {
    (
        StatusCode::SEE_OTHER,
        [
            (header::LOCATION, HeaderValue::from_static(location)),
            (header::SET_COOKIE, cookie),
            (header::CACHE_CONTROL, HeaderValue::from_static("no-store")),
        ],
    )
        .into_response()
}

fn shaped(link: &str) -> bool {
    (1..=64).contains(&link.len())
        && link.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
}

fn bot_id(web: &Web) -> Option<String> {
    let OptionValue::Str(token) = web.core.setting("BOT_TOKEN")? else {
        return None;
    };
    let digits = token.split(':').next()?;
    (!digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())).then(|| digits.to_owned())
}

fn password_set(web: &Web) -> bool {
    matches!(web.core.setting("WEB_ACCESS_PASSWORD"), Some(OptionValue::Str(hash)) if !hash.is_empty())
}

async fn login(web: State<Web>) -> Response {
    if !session::secure_base(&web) {
        return page(&web, NEEDS_HTTPS, None);
    }
    ways(&web, if password_set(&web) { ASK_PASSWORD } else { ASK }, false)
}

async fn link(web: State<Web>, Path(link): Path<String>) -> Response {
    if !shaped(&link) {
        return refused(&format!("/login/{link}"), StatusCode::NOT_FOUND, "Not Found");
    }
    if !session::secure_base(&web) {
        return page(&web, NEEDS_HTTPS, None);
    }
    match web.core.link_user(&link).await {
        Ok(Some(user)) => page(&web, &FORM.replace("{user}", &user.to_string()), Some(&link)),
        Ok(None) => ways(&web, SPENT, true),
        Err(error) => {
            tracing::warn!(%error, "looking up a login link failed");
            error::internal("/login")
        }
    }
}

async fn sign_in(
    web: State<Web>,
    headers: HeaderMap,
    attempts: Extension<Arc<Attempts>>,
    ip: ClientIp,
    Path(link): Path<String>,
) -> Response {
    if !shaped(&link) {
        return refused(&format!("/login/{link}"), StatusCode::NOT_FOUND, "Not Found");
    }
    if !csrf::same_origin(&headers) {
        return refused("/login", StatusCode::FORBIDDEN, "Forbidden");
    }
    if !session::secure_base(&web) {
        return (StatusCode::BAD_REQUEST, page(&web, NEEDS_HTTPS, None)).into_response();
    }
    if !attempts.allow(&[Key::address(ip.0)], now(&web)) {
        return too_many(&web);
    }
    match web.core.redeem(&link).await {
        Ok(new) => match session::set_cookie(&new.cookie) {
            Ok(cookie) => redirect("/tasks", cookie),
            Err(_) => {
                tracing::warn!("the new session cookie holds bytes a header cannot carry");
                error::internal("/login")
            }
        },
        Err(CoreError::Refused(_)) => (StatusCode::UNAUTHORIZED, ways(&web, SPENT, true)).into_response(),
        Err(error) => {
            tracing::warn!(%error, "spending a login link failed");
            error::internal("/login")
        }
    }
}

#[derive(Deserialize)]
struct Password {
    password: String,
}

pub(super) fn now(web: &Web) -> u64 {
    web.clock.now().duration_since(std::time::UNIX_EPOCH).map_or(0, |since| since.as_secs())
}

fn too_many(web: &Web) -> Response {
    let mut response = (StatusCode::TOO_MANY_REQUESTS, ways(web, TOO_MANY, true)).into_response();
    response.headers_mut().insert(header::RETRY_AFTER, HeaderValue::from_static("60"));
    no_store(response)
}

async fn password(
    web: State<Web>,
    headers: HeaderMap,
    attempts: Extension<Arc<Attempts>>,
    ip: ClientIp,
    Form(form): Form<Password>,
) -> Response {
    if !csrf::same_origin(&headers) {
        return refused("/login/password", StatusCode::FORBIDDEN, "Forbidden");
    }
    if !session::secure_base(&web) {
        return (StatusCode::BAD_REQUEST, page(&web, NEEDS_HTTPS, None)).into_response();
    }
    if !attempts.allow(&[Key::address(ip.0), Key::Password], now(&web)) {
        return too_many(&web);
    }
    let opened = if form.password.len() > 1024 { None } else { Some(web.core.password_login(&form.password).await) };
    match opened {
        Some(Ok(new)) => match session::set_cookie(&new.cookie) {
            Ok(cookie) => redirect("/tasks", cookie),
            Err(_) => {
                tracing::warn!("the new session cookie holds bytes a header cannot carry");
                error::internal("/login/password")
            }
        },
        Some(Err(CoreError::Refused(_))) | None => (StatusCode::UNAUTHORIZED, ways(&web, WRONG, true)).into_response(),
        Some(Err(error)) => {
            tracing::warn!(%error, "the password login failed");
            error::internal("/login/password")
        }
    }
}

async fn telegram(
    web: State<Web>,
    headers: HeaderMap,
    attempts: Extension<Arc<Attempts>>,
    ip: ClientIp,
    Form(fields): Form<Vec<(String, String)>>,
) -> Response {
    if !csrf::same_origin(&headers) {
        return refused("/login/telegram", StatusCode::FORBIDDEN, "Forbidden");
    }
    if !session::secure_base(&web) {
        return (StatusCode::BAD_REQUEST, page(&web, NEEDS_HTTPS, None)).into_response();
    }
    let claimed = fields.iter().find(|(key, _)| key == "id").and_then(|(_, id)| id.parse().ok());
    let keys: Vec<Key> = std::iter::once(Key::address(ip.0)).chain(claimed.map(Key::Widget)).collect();
    if !attempts.allow(&keys, now(&web)) {
        return too_many(&web);
    }
    let Some(OptionValue::Str(bot_token)) = web.core.setting("BOT_TOKEN") else {
        return refused("/login/telegram", StatusCode::UNAUTHORIZED, "Unauthorized");
    };
    let Some(id) = widget::verify(&fields, &bot_token, now(&web)) else {
        web.core.login_failed("widget", &ip.0.to_string()).await;
        return refused("/login/telegram", StatusCode::UNAUTHORIZED, "Unauthorized");
    };
    let user = match web.core.identify(id).await {
        Ok(user) => user,
        Err(error) => {
            tracing::warn!(%error, "identifying the widget user failed");
            return error::internal("/login/telegram");
        }
    };
    match web.core.open_session(user, "widget").await {
        Ok(new) => match session::set_cookie(&new.cookie) {
            Ok(cookie) => no_store((StatusCode::NO_CONTENT, [(header::SET_COOKIE, cookie)]).into_response()),
            Err(_) => {
                tracing::warn!("the new session cookie holds bytes a header cannot carry");
                error::internal("/login/telegram")
            }
        },
        Err(CoreError::Refused(_) | CoreError::Auth(_)) => {
            refused("/login/telegram", StatusCode::FORBIDDEN, "Forbidden")
        }
        Err(error) => {
            tracing::warn!(%error, "opening a widget session failed");
            error::internal("/login/telegram")
        }
    }
}

#[derive(Deserialize)]
struct Logout {
    csrf: Option<String>,
}

async fn logout(web: State<Web>, headers: HeaderMap, viewer: Viewer, Form(form): Form<Logout>) -> Response {
    if csrf::check(&viewer, csrf::given(&headers, form.csrf.as_deref())).is_err() {
        return refused("/logout", StatusCode::FORBIDDEN, "Forbidden");
    }
    let Some(cookie) = session::cookie(&headers) else {
        return refused("/logout", StatusCode::BAD_REQUEST, "Bad Request");
    };
    if let Err(error) = web.core.end_session(&viewer.actor, &secret::hash(cookie)).await
        && !matches!(error, CoreError::Refused(_))
    {
        tracing::warn!(%error, "ending a session failed");
        return error::internal("/logout");
    }
    redirect("/login?out", session::clear_cookie())
}

pub fn routes() -> Router<Web> {
    Router::new()
        .route("/login", get(login))
        .route("/login/{link}", get(link).post(sign_in))
        .route("/login/password", post(password))
        .route("/login/telegram", post(telegram))
        .route("/logout", post(logout))
        .layer(Extension(Arc::new(Attempts::default())))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{Harness, OWNER};
    use axum::body::Body;
    use axum::http::{Request, header};
    use http_body_util::BodyExt;
    use rmlx_types::Surface;
    use tower::ServiceExt;

    async fn body(response: Response) -> String {
        let bytes = response.into_body().collect().await.expect("body").to_bytes();
        String::from_utf8_lossy(&bytes).into_owned()
    }

    fn logout(cookie: &str, csrf: Option<&str>) -> Request<Body> {
        Request::post("/logout")
            .header(header::COOKIE, format!("{}={cookie}", session::COOKIE))
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(Body::from(csrf.map_or(String::new(), |csrf| format!("csrf={csrf}"))))
            .expect("request")
    }

    #[tokio::test]
    async fn a_link_is_spent_once_and_logout_ends_the_session() {
        let h = Harness::new("BASE_URL = \"https://rmlx.example\"").await;
        let actor = h.actor(OWNER, Surface::Telegram).await;
        let link = h.web.core.web_login(&actor, None).await.expect("link");

        let response = h.send(Request::get(format!("/login/{link}")).body(Body::empty()).expect("request")).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert!(body(response).await.contains(r#""link":""#), "the page gets the link's form");

        let response = h.send(Request::post(format!("/login/{link}")).body(Body::empty()).expect("request")).await;
        assert_eq!(response.status(), StatusCode::SEE_OTHER);
        assert_eq!(response.headers()[header::LOCATION], "/tasks");
        let set = response.headers()[header::SET_COOKIE].to_str().expect("set-cookie");
        for part in ["__Host-rmlx=", "Path=/", "HttpOnly", "Secure", "SameSite=Lax"] {
            assert!(set.contains(part), "{set}");
        }
        let cookie = set.split(';').next().expect("pair").strip_prefix("__Host-rmlx=").expect("value");

        let response = h.send(Request::post(format!("/login/{link}")).body(Body::empty()).expect("request")).await;
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "the link works once");

        let csrf = h.web.core.session(cookie).await.expect("session").expect("live").csrf;
        let response = h.send(logout(cookie, None)).await;
        assert_eq!(response.status(), StatusCode::FORBIDDEN, "logout without the CSRF token");
        let response = h.send(logout(cookie, Some(&csrf))).await;
        assert_eq!(response.status(), StatusCode::SEE_OTHER);
        assert_eq!(response.headers()[header::LOCATION], "/login?out");
        assert!(h.web.core.session(cookie).await.expect("session").is_none(), "the session is gone");
    }

    #[tokio::test]
    async fn a_forged_widget_payload_is_refused_and_audited() {
        let h = Harness::new("BASE_URL = \"https://rmlx.example\"").await;
        let forged = "id=999&first_name=x&auth_date=1700000000&hash=".to_owned() + &"0".repeat(64);
        let request = Request::post("/login/telegram")
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(Body::from(forged))
            .expect("request");
        assert_eq!(h.send(request).await.status(), StatusCode::UNAUTHORIZED);
        let owner = h.actor(OWNER, Surface::Telegram).await;
        let log = h.web.core.audit_log(&owner, None, 10).await.expect("audit");
        let entry = log.iter().find(|e| e.target.starts_with("widget ")).expect("the failure is audited");
        assert_eq!((entry.actor.0, entry.action.as_str(), entry.result.as_str()), (0, "web_login", "failed"));
    }

    #[tokio::test]
    async fn link_and_widget_attempts_are_limited_per_address() {
        use std::net::SocketAddr;

        use axum::extract::ConnectInfo;

        let h = Harness::new("BASE_URL = \"https://rmlx.example\"").await;
        let app = crate::router::router(h.web.clone());
        let send = |peer: [u8; 4], path: String, body: String| {
            let request = Request::post(path)
                .extension(ConnectInfo(SocketAddr::from((peer, 1))))
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(Body::from(body))
                .expect("request");
            let app = app.clone();
            async move { app.oneshot(request).await.expect("service").status() }
        };
        let forged = || format!("id=999&first_name=x&auth_date=1700000000&hash={}", "0".repeat(64));
        for _ in 0..5 {
            assert_eq!(send([1, 1, 1, 1], "/login/telegram".into(), forged()).await, StatusCode::UNAUTHORIZED);
        }
        let actor = h.actor(OWNER, Surface::Telegram).await;
        let link = h.web.core.web_login(&actor, None).await.expect("link");
        let spend = || send([1, 1, 1, 1], format!("/login/{link}"), String::new());
        assert_eq!(spend().await, StatusCode::TOO_MANY_REQUESTS, "the address is spent");
        let other = send([2, 2, 2, 2], "/login/telegram".into(), forged()).await;
        assert_eq!(other, StatusCode::UNAUTHORIZED, "forged sign-ins don't lock the account they name");
        assert_eq!(send([3, 3, 3, 3], format!("/login/{link}"), String::new()).await, StatusCode::SEE_OTHER);
    }

    #[tokio::test]
    async fn one_strangers_wrong_passwords_lock_nobody_else_out() {
        use std::net::{Ipv6Addr, SocketAddr};

        use axum::extract::ConnectInfo;

        let h = Harness::new("BASE_URL = \"https://rmlx.example\"\nWEB_ACCESS_PASSWORD = \"hunter22\"").await;
        let app = crate::router::router(h.web.clone());
        let send = |peer: u128, password: &str| {
            let request = Request::post("/login/password")
                .extension(ConnectInfo(SocketAddr::from((Ipv6Addr::from(peer), 1))))
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(Body::from(format!("password={password}")))
                .expect("request");
            let app = app.clone();
            async move { app.oneshot(request).await.expect("service").status() }
        };
        let network = 0x2001_0db8_u128 << 96;
        for host in 0..5 {
            assert_eq!(send(network + host, "wrong").await, StatusCode::UNAUTHORIZED);
        }
        assert_eq!(send(network + 9, "wrong").await, StatusCode::TOO_MANY_REQUESTS, "the same /64");
        assert_eq!(send(network + (1 << 64), "hunter22").await, StatusCode::SEE_OTHER);
    }

    #[tokio::test]
    async fn five_password_attempts_a_window() {
        let h = Harness::new("BASE_URL = \"https://rmlx.example\"\nWEB_ACCESS_PASSWORD = \"hunter22\"").await;
        let app = crate::router::router(h.web.clone());
        let attempt = |password: &str| {
            Request::post("/login/password")
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(Body::from(format!("password={password}")))
                .expect("request")
        };

        let response = app.clone().oneshot(attempt("hunter22")).await.expect("service");
        assert_eq!(response.status(), StatusCode::SEE_OTHER);
        assert!(response.headers()[header::SET_COOKIE].to_str().expect("cookie").starts_with("__Host-rmlx="));

        h.clock.advance(std::time::Duration::from_secs(61));
        for _ in 0..5 {
            let response = app.clone().oneshot(attempt("wrong")).await.expect("service");
            assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
            let page = body(response).await;
            assert!(
                page.contains(r#""password":true"#) && page.contains(r#""failed":true"#),
                "the form is there again"
            );
        }
        let response = app.clone().oneshot(attempt("hunter22")).await.expect("service");
        assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(response.headers()[header::RETRY_AFTER], "60");

        h.clock.advance(std::time::Duration::from_secs(61));
        let response = app.clone().oneshot(attempt("hunter22")).await.expect("service");
        assert_eq!(response.status(), StatusCode::SEE_OTHER);
    }
}
