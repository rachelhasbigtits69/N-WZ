//! HTTP for the model providers: redirects off so the key header never reaches another host. `Http::post`: POSTs JSON,
//! retrying once when the provider is busy; `refused`: maps error statuses, logging the error type but never the
//! body's message.

use std::time::Duration;

use rmlx_net::header::{CONTENT_TYPE, HeaderMap, HeaderValue, RETRY_AFTER};
use rmlx_net::{Client, Method, Request, Response, Url};
use rmlx_types::Role;

use crate::llm::LlmError;

const TIMEOUT: Duration = Duration::from_secs(120);
const MAX_WAIT: Duration = Duration::from_secs(20);
const MAX_ERROR_BODY: usize = 64 << 10;

#[derive(Debug)]
pub(crate) struct Http {
    client: Client,
    url: Url,
}

impl Http {
    pub(crate) fn new(url: &str) -> Result<Self, LlmError> {
        let url = Url::parse(url).map_err(|_| LlmError::Unreachable)?;
        let client = Client::guarded_no_follow(Role::Owner, false).map_err(|_| LlmError::Unreachable)?;
        Ok(Self { client, url })
    }

    pub(crate) async fn post(&self, headers: &HeaderMap, body: &[u8]) -> Result<Response, LlmError> {
        let mut retried = false;
        loop {
            let mut request = Request::new(Method::POST, self.url.clone());
            *request.headers_mut() = headers.clone();
            request.headers_mut().insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
            *request.body_mut() = Some(body.to_vec().into());
            *request.timeout_mut() = Some(TIMEOUT);
            let response = self.client.execute(request).await.map_err(|error| {
                tracing::warn!(%error, "the AI provider can't be reached");
                LlmError::Unreachable
            })?;
            let status = response.status().as_u16();
            if response.status().is_success() {
                return Ok(response);
            }
            if matches!(status, 429 | 529) && !retried {
                retried = true;
                tokio::time::sleep(retry_after(&response)).await;
                continue;
            }
            return Err(refused(response).await);
        }
    }
}

fn retry_after(response: &Response) -> Duration {
    let seconds = response.headers().get(RETRY_AFTER).and_then(|v| v.to_str().ok()).and_then(|v| v.parse().ok());
    Duration::from_secs(seconds.unwrap_or(1)).min(MAX_WAIT)
}

async fn refused(mut response: Response) -> LlmError {
    let status = response.status().as_u16();
    let mut body = Vec::new();
    while let Ok(Some(chunk)) = response.chunk().await {
        if body.len() + chunk.len() > MAX_ERROR_BODY {
            break;
        }
        body.extend_from_slice(&chunk);
    }
    let kind = serde_json::from_slice::<serde_json::Value>(&body)
        .ok()
        .and_then(|v| v["error"]["type"].as_str().map(str::to_owned))
        .unwrap_or_default();
    tracing::warn!(status, kind, "the AI provider refused the request");
    if status == 413 { LlmError::TooLong } else { LlmError::Status(status) }
}
