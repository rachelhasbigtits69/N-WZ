//! How a task runs: its queue slots, pipeline, prompts, events and lifecycle.

pub mod events;
pub(crate) mod files;
pub(crate) mod hosts;
pub mod lifecycle;
pub mod pipeline;
pub mod prompts;
pub mod queue;
pub mod resolve;
pub mod steps;
