//! Drive v3 REST calls through the guarded client. `DriveError`: failures and whether to retry, as a rate limit is;
//! `Meta`: file or folder; `Drive::send`: authorised request, new token once on 401; `call`: retries and switches
//! service account on rate limits; `metadata`, `children`.

use std::fmt;
use std::time::Duration;

use rmlx_net::header::{AUTHORIZATION, HeaderValue};
use rmlx_net::{Client, Method, Request, Response, StatusCode, Url, chain};
use serde::Deserialize;
use serde_json::Value;

use crate::auth::Auth;

pub(crate) const API: &str = "https://www.googleapis.com";
pub(crate) const FOLDER: &str = "application/vnd.google-apps.folder";
pub(crate) const TIMEOUT: Duration = Duration::from_secs(60);
const WAITS: [Duration; 2] = [Duration::from_secs(3), Duration::from_secs(4)];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DriveError {
    pub status: Option<u16>,
    pub reason: String,
    pub message: String,
    pub fatal: bool,
}

impl DriveError {
    pub fn network(message: String) -> Self {
        Self { status: None, reason: String::new(), message, fatal: false }
    }

    pub fn local(message: String) -> Self {
        Self { status: None, reason: String::new(), message, fatal: true }
    }

    pub fn status(status: u16, reason: &str, message: &str) -> Self {
        Self { status: Some(status), reason: reason.to_owned(), message: message.to_owned(), fatal: false }
    }

    pub fn transient(&self) -> bool {
        !self.fatal
            && (self.status.is_none_or(|s| s >= 500 || s == 429)
                || self.status == Some(403)
                    && matches!(self.reason.as_str(), "rateLimitExceeded" | "userRateLimitExceeded"))
    }

    pub fn not_found(&self) -> bool {
        self.status == Some(404) || self.message.contains("File not found")
    }

    async fn read(response: Response) -> Self {
        #[derive(Deserialize)]
        struct Body {
            error: Inner,
        }
        #[derive(Deserialize)]
        struct Inner {
            message: String,
            #[serde(default)]
            errors: Vec<Reason>,
        }
        #[derive(Deserialize)]
        struct Reason {
            reason: String,
        }
        let status = response.status().as_u16();
        let text = tokio::time::timeout(TIMEOUT, response.text()).await.ok().and_then(Result::ok).unwrap_or_default();
        match serde_json::from_str::<Body>(&text) {
            Ok(body) => Self::status(status, body.error.errors.first().map_or("", |r| &r.reason), &body.error.message),
            Err(_) => Self::status(status, "", text.trim()),
        }
    }
}

impl fmt::Display for DriveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.status {
            Some(status) => write!(f, "HttpError {status} returned \"{}\". Details: \"{}\"", self.message, self.reason),
            None => f.write_str(&self.message),
        }
    }
}

impl From<rmlx_net::Error> for DriveError {
    fn from(error: rmlx_net::Error) -> Self {
        match error {
            rmlx_net::Error::Http(e) => Self::network(chain(&e)),
            other => Self::local(other.to_string()),
        }
    }
}

impl From<rmlx_net::google::TokenError> for DriveError {
    fn from(error: rmlx_net::google::TokenError) -> Self {
        match error {
            rmlx_net::google::TokenError::Local(message) => Self::local(message),
            rmlx_net::google::TokenError::Network(message) => Self::network(message),
            rmlx_net::google::TokenError::Status { status, reason, detail } => Self::status(status, &reason, &detail),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Meta {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub mime_type: String,
    pub size: Option<String>,
    pub shortcut_details: Option<Shortcut>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Shortcut {
    pub target_id: String,
    pub target_mime_type: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Page {
    #[serde(default)]
    files: Vec<Meta>,
    next_page_token: Option<String>,
}

impl Meta {
    pub fn size(&self) -> u64 {
        self.size.as_deref().and_then(|s| s.parse().ok()).unwrap_or(0)
    }
}

pub(crate) struct Drive {
    pub http: Client,
    base: String,
    pub auth: Auth,
}

impl Drive {
    pub fn new(http: Client, base: &str, auth: Auth) -> Self {
        Self { http, base: base.trim_end_matches('/').to_owned(), auth }
    }

    pub fn url(&self, path: &str, query: &[(&str, &str)]) -> Result<Url, DriveError> {
        let mut url = Url::parse(&format!("{}{path}", self.base)).map_err(|e| DriveError::local(e.to_string()))?;
        if !query.is_empty() {
            url.query_pairs_mut().extend_pairs(query);
        }
        Ok(url)
    }

    pub async fn send(&mut self, build: impl Fn() -> Request) -> Result<Response, DriveError> {
        let mut renewed = false;
        loop {
            let token = self.auth.bearer(&self.http).await?;
            let mut request = build();
            let bearer = HeaderValue::from_str(&format!("Bearer {}", token.expose()))
                .map_err(|e| DriveError::local(e.to_string()))?;
            request.headers_mut().insert(AUTHORIZATION, bearer);
            let response = tokio::time::timeout(TIMEOUT, self.http.execute(request))
                .await
                .map_err(|_| DriveError::network("Drive didn't answer in time".into()))??;
            match response.status() {
                StatusCode::UNAUTHORIZED if !renewed => {
                    renewed = true;
                    self.auth.forget();
                }
                status if status.as_u16() >= 400 => return Err(DriveError::read(response).await),
                _ => return Ok(response),
            }
        }
    }

    pub async fn call(&mut self, build: impl Fn() -> Request) -> Result<Value, DriveError> {
        let mut waits = WAITS.iter();
        loop {
            let error = match self.send(&build).await {
                Ok(response) => match tokio::time::timeout(TIMEOUT, response.text()).await {
                    Ok(Ok(text)) => return serde_json::from_str(&text).map_err(|e| DriveError::local(e.to_string())),
                    Ok(Err(e)) => DriveError::network(chain(&e)),
                    Err(_) => DriveError::network("Drive stalled mid-answer".into()),
                },
                Err(error) => error,
            };
            if matches!(error.reason.as_str(), "userRateLimitExceeded" | "dailyLimitExceeded") && self.auth.rotate() {
                tracing::info!(reason = %error.reason, "trying again");
                continue;
            }
            match waits.next() {
                Some(wait) if error.transient() => tokio::time::sleep(*wait).await,
                _ => return Err(error),
            }
        }
    }

    pub async fn metadata(&mut self, id: &str) -> Result<Meta, DriveError> {
        let fields = [("supportsAllDrives", "true"), ("fields", "name, id, mimeType, size")];
        let url = self.url(&format!("/drive/v3/files/{id}"), &fields)?;
        let value = self.call(|| Request::new(Method::GET, url.clone())).await?;
        serde_json::from_value(value).map_err(|e| DriveError::local(e.to_string()))
    }

    pub async fn children(&mut self, folder: &str) -> Result<Vec<Meta>, DriveError> {
        let q = format!("'{folder}' in parents and trashed = false");
        let (mut items, mut page) = (Vec::new(), None::<String>);
        loop {
            let mut query = vec![
                ("supportsAllDrives", "true"),
                ("includeItemsFromAllDrives", "true"),
                ("q", q.as_str()),
                ("spaces", "drive"),
                ("pageSize", "200"),
                ("fields", "nextPageToken, files(id, name, mimeType, size, shortcutDetails)"),
                ("orderBy", "folder, name"),
            ];
            if let Some(page) = &page {
                query.push(("pageToken", page));
            }
            let url = self.url("/drive/v3/files", &query)?;
            let value = self.call(|| Request::new(Method::GET, url.clone())).await?;
            let next: Page = serde_json::from_value(value).map_err(|e| DriveError::local(e.to_string()))?;
            items.extend(next.files);
            page = next.next_page_token;
            if page.is_none() {
                return Ok(items);
            }
        }
    }
}
