//! The `openai-compat` provider: any chat-completions server, every turn streamed. `OpenAi::new`: endpoint, optional
//! key and models; `events`: one request read to its end and settled before the caller sees it; `json`: structured
//! answer, counted only when the model ended its turn.

mod body;
mod sse;

use async_trait::async_trait;
use futures_util::stream;
use rmlx_net::header::{HeaderMap, HeaderName, HeaderValue};
use rmlx_types::Secret;
use serde_json::Value;

use crate::http::Http;
use crate::llm::{Llm, LlmError, ModelRole, Turn, TurnEvent, TurnStream, Usage};
use sse::Sse;

#[derive(Debug)]
pub struct OpenAi {
    http: Http,
    headers: HeaderMap,
    main: String,
    fast: String,
}

impl OpenAi {
    pub fn new(base: &str, key: Option<&Secret>, main: String, fast: String) -> Result<Self, LlmError> {
        if body::claude_model(&main) || body::claude_model(&fast) {
            return Err(LlmError::Status(400));
        }
        let http = Http::new(&format!("{}/v1/chat/completions", base.trim_end_matches('/')))?;
        let mut headers = HeaderMap::new();
        if let Some(key) = key.filter(|key| !key.expose().is_empty()) {
            let mut value =
                HeaderValue::from_str(&format!("Bearer {}", key.expose())).map_err(|_| LlmError::Status(401))?;
            value.set_sensitive(true);
            headers.insert(HeaderName::from_static("authorization"), value);
        }
        Ok(Self { http, headers, main, fast })
    }

    async fn events(&self, turn: &Turn, format: Option<&Value>) -> Result<Vec<TurnEvent>, LlmError> {
        let model = match turn.model {
            ModelRole::Main => &self.main,
            ModelRole::Fast => &self.fast,
        };
        let request = serde_json::to_vec(&body::body(turn, model, format)).map_err(|_| LlmError::BadAnswer)?;
        let mut response = self.http.post(&self.headers, &request).await?;
        let mut sse = Sse::default();
        while let Some(chunk) = response.chunk().await.map_err(|_| LlmError::Unreachable)? {
            sse.push(&chunk)?;
        }
        let events = crate::claude::stop::settle(sse.finish()?, &turn.tools);
        let usage = events.iter().find(|event| matches!(event, TurnEvent::Usage(_)));
        tracing::debug!(model = model.as_str(), status = 200, ?usage, "AI turn");
        Ok(events)
    }
}

#[async_trait]
impl Llm for OpenAi {
    async fn turn(&self, turn: Turn) -> Result<TurnStream, LlmError> {
        let events = self.events(&turn, None).await?;
        Ok(Box::pin(stream::iter(events.into_iter().map(Ok))))
    }

    async fn json(&self, turn: Turn, schema: &Value) -> Result<(Value, Usage), LlmError> {
        crate::json::settle(self.events(&turn, Some(schema)).await?, schema)
    }
}
