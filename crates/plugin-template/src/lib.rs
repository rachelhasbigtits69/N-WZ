// The mock host for plugin authors: `build` a plugin for `wasm32-wasip2`, load it into `Mock` with fake imports
// (`Fakes`), call its world and check it against the real host's rules; re-exports the plugin API types and manifest.
// `guide`: the pages in `docs/`, compiled only for the documentation and its tests.

#![doc = include_str!("../README.md")]

mod ai;
mod checks;
mod fakes;
mod guest;
#[cfg(any(doc, doctest))]
pub mod guide;
mod imports;
mod mock;

pub use fakes::{Answer, Fakes, ToolRun};
pub use guest::build;
pub use mock::Mock;
pub use rmlx_plugin_api::host::{config, http, log, types};
pub use rmlx_plugin_api::manifest;
