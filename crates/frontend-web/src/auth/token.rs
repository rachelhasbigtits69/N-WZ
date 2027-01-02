//! Bearer tokens for the API, accepted in the `Authorization` header only. `in_query`: refuses any token in a URL,
//! which would end up in logs; `bearer`: asks the core who the token names, never logging it.

use axum::http::StatusCode;
use axum::http::header::AUTHORIZATION;
use axum::http::request::Parts;

use super::Bearer;
use crate::state::Web;

fn in_query(query: &str) -> bool {
    query.split('&').any(|part| {
        let key = part.split_once('=').map_or(part, |(key, _)| key);
        key == "token" || key == "access_token"
    })
}

pub(crate) async fn bearer(parts: &Parts, web: &Web) -> Result<Bearer, StatusCode> {
    if let Some(query) = parts.uri.query()
        && in_query(query)
    {
        return Err(StatusCode::UNAUTHORIZED);
    }
    let header =
        parts.headers.get(AUTHORIZATION).and_then(|value| value.to_str().ok()).ok_or(StatusCode::UNAUTHORIZED)?;
    let (scheme, token) = header.split_once(' ').ok_or(StatusCode::UNAUTHORIZED)?;
    if !scheme.eq_ignore_ascii_case("Bearer") || !token.starts_with("rmlx_") || token.len() > 128 {
        return Err(StatusCode::UNAUTHORIZED);
    }
    match web.core.bearer(token).await {
        Ok(Some((actor, scope))) => {
            let id = token.strip_prefix("rmlx_").and_then(|rest| rest.split_once('_')).map(|(id, _)| id);
            Ok(Bearer { actor, scope, id: id.and_then(|id| u64::from_str_radix(id, 16).ok()).unwrap_or_default() })
        }
        Ok(None) => Err(StatusCode::UNAUTHORIZED),
        Err(e) => {
            tracing::warn!(error = %e, "bearer token check failed");
            Err(StatusCode::INTERNAL_SERVER_ERROR)
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use axum::Router;
    use axum::body::Body;
    use axum::http::Request;
    use axum::routing::get;
    use http_body_util::BodyExt;
    use rmlx_types::{Surface, TokenScope};
    use tower::ServiceExt;

    use crate::auth::Bearer;
    use crate::testing::{Harness, OWNER};

    #[tokio::test]
    async fn bearer_tokens() {
        let h = Harness::new("").await;
        let owner = h.actor(OWNER, Surface::Web).await;
        let web = h.web.clone();
        let app = Router::new()
            .route("/probe", get(|b: Bearer| async move { format!("{:?}", b.scope) }))
            .with_state(web.clone());

        let read = web.core.create_token(&owner, TokenScope::Read, "t", None).await.unwrap();
        let probe = |query: &str, header: bool| {
            let mut builder = Request::builder().uri(format!("/probe{query}"));
            if header {
                builder = builder.header("Authorization", format!("Bearer {}", read.token));
            }
            builder.body(Body::empty()).unwrap()
        };

        let response = app.clone().oneshot(probe("", true)).await.unwrap();
        assert_eq!(response.status(), axum::http::StatusCode::OK);
        let body = response.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(body, "Read");

        for query in [format!("?token={}", read.token), format!("?access_token={}", read.token)] {
            let response = app.clone().oneshot(probe(&query, true)).await.unwrap();
            assert_eq!(response.status(), axum::http::StatusCode::UNAUTHORIZED);
            let response = app.clone().oneshot(probe(&query, false)).await.unwrap();
            assert_eq!(response.status(), axum::http::StatusCode::UNAUTHORIZED);
        }

        web.core.revoke_token(&owner, &read.record.id).await.unwrap();
        let response = app.clone().oneshot(probe("", true)).await.unwrap();
        assert_eq!(response.status(), axum::http::StatusCode::UNAUTHORIZED);

        let short = web.core.create_token(&owner, TokenScope::Read, "d", Some(1)).await.unwrap();
        h.clock.advance(Duration::from_secs(2 * 86_400));
        let response = app
            .oneshot(
                Request::builder()
                    .uri("/probe")
                    .header("Authorization", format!("Bearer {}", short.token))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), axum::http::StatusCode::UNAUTHORIZED);
    }
}
