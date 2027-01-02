//! The `claude` provider: the Anthropic Messages API over plain HTTP, every turn streamed. `Claude::new`: endpoint,
//! key, main and fast models; `events`: one request read to its end and settled before the caller sees any; `json`:
//! structured answer, counted only when the model ended its turn.

mod body;
mod sse;
pub(crate) mod stop;

use async_trait::async_trait;
use futures_util::stream;
use rmlx_net::header::{HeaderMap, HeaderName, HeaderValue};
use rmlx_types::Secret;
use serde_json::Value;

use crate::http::Http;
use crate::llm::{Llm, LlmError, ModelRole, Turn, TurnEvent, TurnStream, Usage};
use sse::Sse;

pub const DEFAULT_BASE: &str = "https://api.anthropic.com";

#[derive(Debug)]
pub struct Claude {
    http: Http,
    headers: HeaderMap,
    main: String,
    fast: String,
}

impl Claude {
    pub fn new(base: &str, key: &Secret, main: String, fast: String) -> Result<Self, LlmError> {
        let http = Http::new(&format!("{}/v1/messages", base.trim_end_matches('/')))?;
        let mut key = HeaderValue::from_str(key.expose()).map_err(|_| LlmError::Status(401))?;
        key.set_sensitive(true);
        let mut headers = HeaderMap::new();
        headers.insert(HeaderName::from_static("x-api-key"), key);
        headers.insert(HeaderName::from_static("anthropic-version"), HeaderValue::from_static(body::VERSION));
        Ok(Self { http, headers, main, fast })
    }

    async fn events(&self, turn: &Turn, format: Option<&Value>) -> Result<Vec<TurnEvent>, LlmError> {
        let model = match turn.model {
            ModelRole::Main => &self.main,
            ModelRole::Fast => &self.fast,
        };
        let mut headers = self.headers.clone();
        if body::falls_back(model) {
            headers.insert(HeaderName::from_static("anthropic-beta"), HeaderValue::from_static(body::FALLBACK_BETA));
        }
        let request = serde_json::to_vec(&body::body(turn, model, format)).map_err(|_| LlmError::BadAnswer)?;
        let mut response = self.http.post(&headers, &request).await?;
        let mut sse = Sse::default();
        while let Some(chunk) = response.chunk().await.map_err(|_| LlmError::Unreachable)? {
            sse.push(&chunk)?;
        }
        let events = stop::settle(sse.finish()?, &turn.tools);
        let usage = events.iter().find(|event| matches!(event, TurnEvent::Usage(_)));
        tracing::debug!(model = model.as_str(), status = 200, ?usage, "AI turn");
        Ok(events)
    }
}

#[async_trait]
impl Llm for Claude {
    async fn turn(&self, turn: Turn) -> Result<TurnStream, LlmError> {
        let events = self.events(&turn, None).await?;
        Ok(Box::pin(stream::iter(events.into_iter().map(Ok))))
    }

    async fn json(&self, turn: Turn, schema: &Value) -> Result<(Value, Usage), LlmError> {
        crate::json::settle(self.events(&turn, Some(schema)).await?, schema)
    }
}
