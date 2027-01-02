//! The `Llm` trait and the plain data of a model turn. `Llm`: `turn` streams an answer, `json` returns a
//! schema-fitting one; `Turn`, `Message`, `Block`, `TurnEvent`, `Usage`, `Stop`, `LlmError`. `system` and `tools` stay
//! byte-identical across a conversation; `Opaque` blocks are sent back unchanged.

use std::sync::Arc;

use futures_util::stream::BoxStream;
use rmlx_engine::core::ops::ToolDef;
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelRole {
    Main,
    Fast,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effort {
    Low,
    Medium,
    High,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Block {
    Text(String),
    ToolUse { id: String, name: String, input: Value },
    ToolResult { id: String, content: String, is_error: bool },
    Opaque(Value),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Speaker {
    User,
    Assistant,
    System,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Message {
    pub speaker: Speaker,
    pub blocks: Arc<[Block]>,
}

#[derive(Debug, Clone)]
pub struct Turn {
    pub system: Arc<[Block]>,
    pub tools: Arc<[ToolDef]>,
    pub history: Arc<[Message]>,
    pub context: Option<String>,
    pub effort: Effort,
    pub max_output: u32,
    pub model: ModelRole,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Usage {
    pub input: u32,
    pub output: u32,
    pub cache_read: u32,
    pub cache_write: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Stop {
    End,
    ToolUse,
    Refusal { category: Option<String> },
    Length,
}

#[derive(Debug, Clone, PartialEq)]
pub enum TurnEvent {
    Text(String),
    Opaque(Value),
    ToolCall { id: String, name: String, input: Value },
    BadToolCall { id: String, name: String, input: Value, error: String },
    Usage(Usage),
    Stop(Stop),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum LlmError {
    #[error("the provider can't be reached")]
    Unreachable,
    #[error("the provider answered {0}")]
    Status(u16),
    #[error("the provider's answer couldn't be read")]
    BadAnswer,
    #[error("the request is too long for the model")]
    TooLong,
}

pub type TurnStream = BoxStream<'static, Result<TurnEvent, LlmError>>;

#[async_trait::async_trait]
pub trait Llm: Send + Sync {
    async fn turn(&self, turn: Turn) -> Result<TurnStream, LlmError>;
    async fn json(&self, turn: Turn, schema: &Value) -> Result<(Value, Usage), LlmError>;
}
