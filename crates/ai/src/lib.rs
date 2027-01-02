//! The `rmlx-ai` crate: the `Llm` trait, its providers and the agent loop.

pub mod agent;
pub mod assistant;
pub mod budget;
pub mod claude;
pub mod complete;
pub mod conversations;
pub mod explain;
pub mod http;
pub mod json;
pub mod llm;
pub mod names;
pub mod openai;
pub mod prompt;
mod sse;
#[cfg(test)]
mod testing;
