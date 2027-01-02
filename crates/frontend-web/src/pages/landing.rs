//! The landing page. `landing`: the bot's name and version, with no bot state.

use axum::Router;
use axum::extract::State;
use axum::response::Response;
use axum::routing::get;
use serde_json::json;

use crate::state::Web;

async fn landing(State(web): State<Web>) -> Response {
    super::site(&json!({ "name": &*web.name, "version": rmlx_engine::VERSION }))
}

pub fn routes() -> Router<Web> {
    Router::new().route("/", get(landing))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::{Request, StatusCode, header};
    use http_body_util::BodyExt;
    use tower::ServiceExt;

    async fn body(response: Response) -> String {
        let bytes = response.into_body().collect().await.expect("body");
        String::from_utf8_lossy(&bytes.to_bytes()).into_owned()
    }

    #[tokio::test]
    async fn landing_page() {
        let h = crate::testing::Harness::new("").await;
        let app = crate::pages::routes().with_state(h.web.clone());
        let response =
            app.clone().oneshot(Request::get("/").body(Body::empty()).expect("request")).await.expect("service");
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()[header::CONTENT_TYPE], "text/html; charset=utf-8");
        let page = body(response).await;
        assert!(page.contains(r#"{"name":"RMLX","version":""#));
        for banned in ["<script>", " onclick=", "fonts.googleapis"] {
            assert!(!page.contains(banned), "the landing page holds {banned}");
        }

        let response = app
            .oneshot(Request::get("/assets/theme.css").body(Body::empty()).expect("request"))
            .await
            .expect("service");
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()[header::CONTENT_TYPE], "text/css");
        let css = body(response).await;
        assert!(!css.contains("@import"));
        assert!(!css.contains("url(http"));
    }
}
