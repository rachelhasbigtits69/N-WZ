//! Client for qBittorrent's WebUI API v2, reaching only the daemon's port. `Api::connect`: logs in and reads the
//! version; `get`, `post`, `call`: send with the session cookie, logging in again once if refused; `Form`, `encode`:
//! form or multipart bodies.

mod auth;
mod search;
mod torrents;

use std::fmt;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;

use rmlx_net::header::{CONTENT_TYPE, COOKIE, HeaderValue, REFERER};
use rmlx_net::{Client, Method, Request, Response, StatusCode, Url};
use rmlx_types::{Secret, Settings};
pub(crate) use search::SearchResult;
use serde::Deserialize;
pub(crate) use torrents::{Add, File, Torrent};

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) enum ApiError {
    #[error("qBittorrent is unreachable: {0}")]
    Transport(String),
    #[error("qBittorrent answered {status}: {text}")]
    Status { status: u16, text: String },
}

pub(crate) fn transport(error: impl std::fmt::Display) -> ApiError {
    ApiError::Transport(error.to_string())
}

pub(crate) fn parse<T: for<'de> Deserialize<'de>>(text: &str) -> Result<T, ApiError> {
    serde_json::from_str(text).map_err(transport)
}

#[derive(Debug, Default)]
pub(crate) struct Form {
    pub fields: Vec<(&'static str, String)>,
    pub file: Option<Vec<u8>>,
}

impl Form {
    pub(crate) fn of(fields: &[(&'static str, &str)]) -> Self {
        Self { fields: fields.iter().map(|(k, v)| (*k, (*v).to_owned())).collect(), file: None }
    }
}

pub(crate) struct Api {
    http: Client,
    base: Url,
    referer: HeaderValue,
    password: Secret,
    settings: Arc<dyn Settings>,
    cookie: tokio::sync::Mutex<Option<HeaderValue>>,
    pub(crate) v5: bool,
}

impl fmt::Debug for Api {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Api").field("base", &self.base).field("v5", &self.v5).finish_non_exhaustive()
    }
}

impl Api {
    pub(crate) async fn connect(port: u16, password: &Secret, settings: Arc<dyn Settings>) -> Result<Self, ApiError> {
        let http = Client::trusted(SocketAddr::from((Ipv4Addr::LOCALHOST, port))).map_err(transport)?;
        let origin = format!("http://127.0.0.1:{port}");
        let base = Url::parse(&format!("{origin}/api/v2/")).map_err(transport)?;
        let referer = HeaderValue::from_str(&origin).map_err(transport)?;
        let cookie = tokio::sync::Mutex::default();
        let password = password.clone();
        let mut api = Self { http, base, referer, password, settings, cookie, v5: false };
        api.v5 = at_least(&api.get("app/webapiVersion", &[]).await?, (2, 11));
        Ok(api)
    }

    pub(crate) fn addr(&self) -> SocketAddr {
        SocketAddr::from((Ipv4Addr::LOCALHOST, self.base.port().unwrap_or(0)))
    }

    pub(crate) async fn session(&self) -> Result<HeaderValue, ApiError> {
        self.get("app/version", &[]).await?;
        let cookie = self.cookie.lock().await;
        cookie.clone().ok_or_else(|| ApiError::Status { status: 403, text: "not logged in".into() })
    }

    pub(crate) async fn get(&self, path: &str, query: &[(&str, &str)]) -> Result<String, ApiError> {
        let mut url = self.base.join(path).map_err(transport)?;
        if !query.is_empty() {
            url.query_pairs_mut().extend_pairs(query);
        }
        self.call(|| Request::new(Method::GET, url.clone())).await
    }

    pub(crate) async fn post(&self, path: &str, form: &Form) -> Result<String, ApiError> {
        let url = self.base.join(path).map_err(transport)?;
        let (kind, body) = encode(form);
        let kind = HeaderValue::from_str(&kind).map_err(transport)?;
        self.call(|| {
            let mut request = Request::new(Method::POST, url.clone());
            request.headers_mut().insert(CONTENT_TYPE, kind.clone());
            *request.body_mut() = Some(body.clone().into());
            request
        })
        .await
    }

    async fn call(&self, make: impl Fn() -> Request) -> Result<String, ApiError> {
        let mut cookie = self.cookie.lock().await;
        let mut fresh = false;
        loop {
            if cookie.is_none() {
                *cookie = Some(auth::login(self).await?);
                fresh = true;
            }
            let response = self.send(make(), cookie.as_ref()).await?;
            if response.status() == StatusCode::FORBIDDEN && !fresh {
                *cookie = None;
                continue;
            }
            return text(response).await;
        }
    }

    async fn send(&self, mut request: Request, cookie: Option<&HeaderValue>) -> Result<Response, ApiError> {
        request.headers_mut().insert(REFERER, self.referer.clone());
        if let Some(cookie) = cookie {
            request.headers_mut().insert(COOKIE, cookie.clone());
        }
        self.http.execute(request).await.map_err(transport)
    }
}

async fn text(response: Response) -> Result<String, ApiError> {
    let status = response.status();
    let text = response.text().await.map_err(|e| transport(e.without_url()))?;
    if status.is_success() { Ok(text) } else { Err(ApiError::Status { status: status.as_u16(), text }) }
}

const BOUNDARY: &str = "rmlx-form-7d1c94e0";

fn encode(form: &Form) -> (String, Vec<u8>) {
    let Some(file) = &form.file else {
        let text = url::form_urlencoded::Serializer::new(String::new()).extend_pairs(&form.fields).finish();
        return ("application/x-www-form-urlencoded".into(), text.into_bytes());
    };
    let mut body = Vec::new();
    for (name, value) in &form.fields {
        body.extend(
            format!("--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n").bytes(),
        );
    }
    body.extend(
        format!(
            "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"torrents\"; filename=\"task.torrent\"\r\n\
             Content-Type: application/x-bittorrent\r\n\r\n"
        )
        .bytes(),
    );
    body.extend(file);
    body.extend(format!("\r\n--{BOUNDARY}--\r\n").bytes());
    (format!("multipart/form-data; boundary={BOUNDARY}"), body)
}

fn at_least(version: &str, want: (u32, u32)) -> bool {
    let mut parts = version.trim().trim_start_matches('v').split('.').map(|p| p.parse().unwrap_or(0));
    (parts.next().unwrap_or(0), parts.next().unwrap_or(0)) >= want
}
