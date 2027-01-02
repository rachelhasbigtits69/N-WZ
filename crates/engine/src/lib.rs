//! The engine crate's root: queue, pipeline, provider registry, events, prompts, auth, settings and i18n.

pub mod access;
pub mod args;
pub mod clock;
pub mod config;
pub mod core;
pub mod crypto;
pub mod images;
pub mod registry;
pub mod runtime;
pub mod stats;
pub mod telemetry;
pub mod vault;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const COMMIT: Option<&str> = option_env!("RMLX_COMMIT");

#[cfg(test)]
mod testing;
