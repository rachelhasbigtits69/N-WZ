//! Embedded pages and assets. `site`: the one built page of the site with the values it needs, as JSON the browser never
//! runs; `values`: the same values alone, for a page opened from another; `html`, `render`: the player's template;
//! `health`: the health route; `asset`: a file, kept by browsers for good when its name holds its hash; `routes`.

pub mod landing;

use std::sync::LazyLock;

use axum::extract::Path;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use minijinja::Environment;
use serde::Serialize;
use serde_json::Value;

use crate::error;
use crate::state::Web;

pub mod account;
pub mod login;
pub mod panel;
pub mod tasks;

#[derive(rust_embed::Embed)]
#[folder = "templates/"]
struct Templates;

#[derive(rust_embed::Embed)]
#[folder = "assets/"]
struct Assets;

static TEMPLATES: LazyLock<Environment<'static>> = LazyLock::new(|| {
    let mut env = Environment::new();
    env.set_loader(|name| Ok(Templates::get(name).map(|file| String::from_utf8_lossy(&file.data).into_owned())));
    env
});

pub fn render(name: &str, context: impl Serialize) -> Result<String, minijinja::Error> {
    TEMPLATES.get_template(name)?.render(minijinja::value::Serde(context))
}

pub fn site(values: &Value) -> Response {
    let Some(page) = Templates::get("app.html") else {
        tracing::error!("the site isn't built into this program");
        return error::internal("");
    };
    let boot = values.to_string().replace('<', "\\u003c");
    let body = String::from_utf8_lossy(&page.data).replacen("__BOOT__", &boot, 1);
    ([(header::CONTENT_TYPE, "text/html; charset=utf-8"), (header::CACHE_CONTROL, "no-store")], body).into_response()
}

pub fn values(headers: &HeaderMap, values: &Value) -> Response {
    let wants = headers.get(header::ACCEPT).and_then(|accept| accept.to_str().ok());
    if wants.is_some_and(|accept| accept.contains("application/json")) {
        return ([(header::CACHE_CONTROL, "no-store")], Json(values)).into_response();
    }
    site(values)
}

pub fn html(name: &str, context: impl Serialize) -> Response {
    match render(name, context) {
        Ok(body) => (
            StatusCode::OK,
            [
                (header::CONTENT_TYPE, "text/html; charset=utf-8"),
                (header::CACHE_CONTROL, "no-cache, no-store, must-revalidate"),
            ],
            body,
        )
            .into_response(),
        Err(err) => {
            tracing::error!(%err, "render {name}");
            error::internal("")
        }
    }
}

async fn health() -> Response {
    (StatusCode::OK, [(header::CACHE_CONTROL, "no-store")], "ok").into_response()
}

const KEPT: &str = "public, max-age=31536000, immutable";
const CHECKED: &str = "no-cache, must-revalidate";

async fn asset(Path(path): Path<String>, headers: HeaderMap) -> Response {
    if path.contains("..") || path.contains('\\') {
        return error::respond(&format!("/assets/{path}"), StatusCode::NOT_FOUND, "Not Found");
    }
    let Some(file) = Assets::get(&path) else {
        return error::respond(&format!("/assets/{path}"), StatusCode::NOT_FOUND, "Not Found");
    };
    let cache = if path.starts_with("app/immutable/") { KEPT } else { CHECKED };
    let etag = format!(
        "\"{}\"",
        file.metadata.sha256_hash()[..8].iter().map(|byte| format!("{byte:02x}")).collect::<String>()
    );
    if headers.get(header::IF_NONE_MATCH).is_some_and(|tag| tag == etag.as_str()) {
        return (
            StatusCode::NOT_MODIFIED,
            [(header::ETAG, etag.as_str()), (header::CACHE_CONTROL, cache)],
            axum::body::Body::empty(),
        )
            .into_response();
    }
    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, file.metadata.mimetype()),
            (header::ETAG, etag.as_str()),
            (header::CACHE_CONTROL, cache),
        ],
        axum::body::Body::from(file.data),
    )
        .into_response()
}

pub fn routes() -> Router<Web> {
    Router::new().route("/health", get(health)).route("/assets/{*path}", get(asset)).merge(landing::routes())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::Request;
    use http_body_util::BodyExt;
    use tower::ServiceExt;

    async fn app() -> Router {
        let h = crate::testing::Harness::new("").await;
        routes().with_state(h.web).fallback(error::not_found)
    }

    async fn body(response: Response) -> String {
        let bytes = response.into_body().collect().await.expect("body");
        String::from_utf8_lossy(&bytes.to_bytes()).into_owned()
    }

    #[tokio::test]
    async fn errors_and_assets() {
        let app = app().await;
        let response =
            app.clone().oneshot(Request::get("/health").body(Body::empty()).expect("request")).await.expect("service");
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        assert_eq!(body(response).await, "ok");

        let response =
            app.clone().oneshot(Request::get("/api/x").body(Body::empty()).expect("request")).await.expect("service");
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        assert_eq!(response.headers()[header::CONTENT_TYPE], "application/json");
        assert_eq!(body(response).await, r#"{"error":"Not Found"}"#);

        let response =
            app.clone().oneshot(Request::get("/x").body(Body::empty()).expect("request")).await.expect("service");
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        assert_eq!(response.headers()[header::CONTENT_TYPE], "text/html; charset=utf-8");
        assert!(body(response).await.contains("<h1>404: Not Found</h1>"));

        let first = app
            .clone()
            .oneshot(Request::get("/assets/theme.css").body(Body::empty()).expect("request"))
            .await
            .expect("service");
        assert_eq!(first.status(), StatusCode::OK);
        let etag = first.headers()[header::ETAG].clone();
        assert_eq!(first.headers()[header::CACHE_CONTROL], "no-cache, must-revalidate");
        assert!(body(first).await.contains("--accent"));

        let second = app
            .oneshot(
                Request::get("/assets/theme.css")
                    .header(header::IF_NONE_MATCH, etag.clone())
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("service");
        assert_eq!(second.status(), StatusCode::NOT_MODIFIED);
        assert_eq!(second.headers()[header::ETAG], etag);
        assert!(body(second).await.is_empty());
    }

    #[test]
    fn every_file_a_page_names_is_embedded() {
        for name in Templates::iter() {
            let page = Templates::get(&name).expect("template");
            let page = String::from_utf8_lossy(&page.data);
            let named = page.split("\"/assets/").skip(1).filter_map(|rest| rest.split(['"', '?']).next());
            for path in named {
                assert!(Assets::get(path).is_some(), "{name} names {path}");
            }
        }
        let scripts = Assets::iter().filter(|name| name.starts_with("app/") && name.ends_with(".js"));
        for name in scripts {
            let script = Assets::get(&name).expect("script");
            let script = String::from_utf8_lossy(&script.data);
            for path in script.split("\"/assets/").skip(1).filter_map(|rest| rest.split('"').next()) {
                assert!(Assets::get(path).is_some(), "{name} loads {path}");
            }
        }
    }

    #[tokio::test]
    async fn values_cannot_leave_their_block_or_run() {
        let evil = serde_json::json!({ "name": "</script><script>alert(1)</script><!--" });
        let page = body(site(&evil)).await;
        let block = page.split(r#"id="boot">"#).nth(1).and_then(|rest| rest.split("</script>").next()).expect("block");
        assert_eq!(serde_json::from_str::<Value>(block).expect("JSON"), evil);
        assert!(!page.contains("alert(1)</script>"));
        assert!(!page.contains("<script>"), "the policy runs no inline script");
    }
}
