//! Fetches a feed through the guarded client: the subscriber's role limits reachable addresses, with body cap and
//! timeout. `Fetch`: the trait; `Net`: the real fetcher.

use std::time::Duration;

use async_trait::async_trait;
use rmlx_net::header::{ACCEPT, ACCEPT_LANGUAGE, HeaderValue, USER_AGENT};
use rmlx_net::{Client, Method, Request, Url};
use rmlx_types::Role;
use thiserror::Error;

const TIMEOUT: Duration = Duration::from_secs(60);
pub const MAX_BODY: usize = 5 << 20;

#[derive(Debug, Error)]
pub enum FetchError {
    #[error("{0}")]
    Failed(String),
    #[error("The feed is over {} MiB", MAX_BODY >> 20)]
    TooBig,
    #[error("The server answered {0}")]
    Status(u16),
    #[error("The request timed out")]
    Timeout,
}

#[async_trait]
pub trait Fetch: Send + Sync + std::fmt::Debug {
    async fn get(&self, url: &str, role: Role, private: bool) -> Result<String, FetchError>;
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Net;

#[async_trait]
impl Fetch for Net {
    async fn get(&self, url: &str, role: Role, private: bool) -> Result<String, FetchError> {
        let fetch = async {
            let failed = |e: &dyn ToString| FetchError::Failed(e.to_string());
            let client = Client::guarded(role, private).map_err(|e| failed(&e))?;
            let mut request = Request::new(Method::GET, Url::parse(url).map_err(|e| failed(&e))?);
            let headers = request.headers_mut();
            headers.insert(USER_AGENT, HeaderValue::from_static(AGENT));
            headers.insert(
                ACCEPT,
                HeaderValue::from_static("text/html,application/xhtml+xml,application/xml;q=0.9,image/webp,*/*;q=0.8"),
            );
            headers.insert(ACCEPT_LANGUAGE, HeaderValue::from_static("en-US,en;q=0.5"));
            let mut response = client.execute(request).await.map_err(|e| failed(&e))?;
            if !response.status().is_success() {
                return Err(FetchError::Status(response.status().as_u16()));
            }
            let mut body = Vec::new();
            while let Some(chunk) = response.chunk().await.map_err(|e| failed(&rmlx_net::Error::from(e)))? {
                if body.len() + chunk.len() > MAX_BODY {
                    return Err(FetchError::TooBig);
                }
                body.extend_from_slice(&chunk);
            }
            Ok(String::from_utf8_lossy(&body).into_owned())
        };
        tokio::time::timeout(TIMEOUT, fetch).await.unwrap_or(Err(FetchError::Timeout))
    }
}

const AGENT: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/117.0.0.0 Safari/537.36";

#[cfg(test)]
mod tests;
