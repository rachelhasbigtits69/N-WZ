//! The web frontend: HTTP API, WebSocket events, file selector, stream server and player pages, with `router` merging
//! their routes over one shared state.

pub mod ai;
pub mod api;
pub mod auth;
pub mod daemon;
pub mod error;
pub mod http;
pub mod mcp;
pub mod pages;
pub mod player;
pub mod router;
pub mod select;
pub mod state;
pub mod stream;
#[cfg(test)]
mod testing;
