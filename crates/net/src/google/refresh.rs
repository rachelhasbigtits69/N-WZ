//! Gets access tokens through the guarded client, kept in memory only. `refresh`: from a refresh token; `token`: posts
//! a form to the token endpoint; `Access`: token and expiry.

use std::time::{Duration, Instant};

use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use rmlx_types::Secret;
use serde::Deserialize;

use crate::google::pickle::OAuth;
use crate::header::{CONTENT_TYPE, HeaderValue};
use crate::{Client, Error, Method, Request, Url, chain};

const TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Debug, Clone)]
pub struct Access {
    pub token: Secret,
    pub until: Instant,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TokenError {
    #[error("{0}")]
    Local(String),
    #[error("{0}")]
    Network(String),
    #[error("{status}: {detail}")]
    Status { status: u16, reason: String, detail: String },
}

#[derive(Deserialize)]
struct Answer {
    access_token: Option<String>,
    expires_in: Option<u64>,
    error: Option<String>,
    error_description: Option<String>,
}

pub async fn refresh(http: &Client, oauth: &OAuth, scopes: &[&str]) -> Result<Access, TokenError> {
    let scope = scopes.join(" ");
    let mut form = vec![
        ("grant_type", "refresh_token"),
        ("refresh_token", oauth.refresh_token.expose()),
        ("client_id", oauth.client_id.as_str()),
        ("client_secret", oauth.client_secret.expose()),
    ];
    if !scopes.is_empty() {
        form.push(("scope", scope.as_str()));
    }
    token(http, &oauth.token_uri, &form).await
}

pub async fn token(http: &Client, uri: &str, form: &[(&str, &str)]) -> Result<Access, TokenError> {
    let url = Url::parse(uri).map_err(|e| TokenError::Local(format!("token_uri: {e}")))?;
    let body = form
        .iter()
        .map(|(k, v)| format!("{k}={}", utf8_percent_encode(v, NON_ALPHANUMERIC)))
        .collect::<Vec<_>>()
        .join("&");
    let mut request = Request::new(Method::POST, url);
    request.headers_mut().insert(CONTENT_TYPE, HeaderValue::from_static("application/x-www-form-urlencoded"));
    *request.body_mut() = Some(body.into());
    let response = tokio::time::timeout(TIMEOUT, http.execute(request))
        .await
        .map_err(|_| TokenError::Network("the token endpoint didn't answer".into()))?
        .map_err(TokenError::from)?;
    let status = response.status().as_u16();
    let text = tokio::time::timeout(TIMEOUT, response.text())
        .await
        .map_err(|_| TokenError::Network("the token endpoint stalled".into()))?
        .map_err(|e| TokenError::Network(e.to_string()))?;
    let answer: Answer =
        serde_json::from_str(&text).map_err(|_| TokenError::Status { status, reason: String::new(), detail: text })?;
    match answer.access_token {
        Some(token) if status < 400 => Ok(Access {
            token: Secret::new(token),
            until: Instant::now() + Duration::from_secs(answer.expires_in.unwrap_or(3600).min(86_400)),
        }),
        _ => {
            let reason = answer.error.unwrap_or_default();
            let detail = answer.error_description.unwrap_or_else(|| reason.clone());
            Err(TokenError::Status { status, reason, detail })
        }
    }
}

impl From<Error> for TokenError {
    fn from(error: Error) -> Self {
        match error {
            Error::Http(e) => Self::Network(chain(&e)),
            other => Self::Local(other.to_string()),
        }
    }
}
