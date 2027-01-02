//! The YouTube Data API through the guarded client. `Api::send`: authorised request, rebuilt once with a new token
//! after a 401, 400 and above an error; `call`, `json`: JSON answers; `YtError`: failures, `transient` for
//! retry-worthy ones.

use std::fmt;
use std::time::Duration;

use rmlx_net::header::{AUTHORIZATION, HeaderValue};
use rmlx_net::{Client, Request, Response, StatusCode, Url, chain};
use rmlx_types::TaskError;
use serde_json::Value;

use super::auth::Auth;

pub(crate) const TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum YtError {
    Http { status: Option<u16>, message: String, fatal: bool },
    Auth(TaskError),
}

impl YtError {
    pub fn local(message: String) -> Self {
        Self::Http { status: None, message, fatal: true }
    }

    pub fn network(message: String) -> Self {
        Self::Http { status: None, message, fatal: false }
    }

    pub fn transient(&self) -> bool {
        match self {
            Self::Auth(_) => false,
            Self::Http { status, fatal, .. } => {
                !fatal && status.is_none_or(|s| matches!(s, 500 | 502 | 503 | 504 | 429))
            }
        }
    }

    async fn read(response: Response) -> Self {
        let status = response.status().as_u16();
        let text = tokio::time::timeout(TIMEOUT, response.text()).await.ok().and_then(Result::ok).unwrap_or_default();
        let message = serde_json::from_str::<Value>(&text)
            .ok()
            .and_then(|value| value["error"]["message"].as_str().map(str::to_owned));
        match message {
            Some(message) => Self::Http { status: Some(status), message, fatal: false },
            None => Self::Http { status: Some(status), message: text.trim().to_owned(), fatal: false },
        }
    }
}

impl fmt::Display for YtError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Auth(error) => error.fmt(f),
            Self::Http { status: Some(status), message, .. } => {
                write!(f, "HttpError {status} returned \"{message}\"")
            }
            Self::Http { status: None, message, .. } => f.write_str(message),
        }
    }
}

impl From<rmlx_net::Error> for YtError {
    fn from(error: rmlx_net::Error) -> Self {
        match error {
            rmlx_net::Error::Http(e) => Self::network(chain(&e)),
            other => Self::local(other.to_string()),
        }
    }
}

pub(crate) struct Api {
    http: Client,
    base: String,
    pub auth: Auth,
}

impl Api {
    pub fn new(http: Client, base: &str, auth: Auth) -> Self {
        Self { http, base: base.trim_end_matches('/').to_owned(), auth }
    }

    pub fn url(&self, path: &str, query: &[(&str, &str)]) -> Result<Url, YtError> {
        let mut url = Url::parse(&format!("{}{path}", self.base)).map_err(|e| YtError::local(e.to_string()))?;
        if !query.is_empty() {
            url.query_pairs_mut().extend_pairs(query);
        }
        Ok(url)
    }

    pub async fn send(&mut self, build: impl Fn() -> Request) -> Result<Response, YtError> {
        let mut renewed = false;
        loop {
            let token = self.auth.bearer(&self.http).await.map_err(YtError::Auth)?;
            let mut request = build();
            let bearer = HeaderValue::from_str(&format!("Bearer {}", token.expose()))
                .map_err(|e| YtError::local(e.to_string()))?;
            request.headers_mut().insert(AUTHORIZATION, bearer);
            let response = tokio::time::timeout(TIMEOUT, self.http.execute(request))
                .await
                .map_err(|_| YtError::network("YouTube didn't answer in time".into()))??;
            match response.status() {
                StatusCode::UNAUTHORIZED if !renewed => {
                    renewed = true;
                    self.auth.forget();
                }
                status if status.as_u16() >= 400 => return Err(YtError::read(response).await),
                _ => return Ok(response),
            }
        }
    }

    pub async fn call(&mut self, build: impl Fn() -> Request) -> Result<Value, YtError> {
        let response = self.send(build).await?;
        self.json(response).await
    }

    pub async fn json(&self, response: Response) -> Result<Value, YtError> {
        let text = match tokio::time::timeout(TIMEOUT, response.text()).await {
            Ok(Ok(text)) => text,
            Ok(Err(e)) => return Err(YtError::network(chain(&e))),
            Err(_) => return Err(YtError::network("YouTube stalled mid-answer".into())),
        };
        serde_json::from_str(&text).map_err(|e| YtError::local(e.to_string()))
    }
}
