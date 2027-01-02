//! The wasmtime plugin host: loading, permissions, host functions, precompile cache, install and uninstall.

mod adapt;
mod grants;
mod host;
mod lifecycle;
mod runtime;
mod source;

pub use adapt::{
    PluginCommand, PluginCompressor, PluginDownloader, PluginExtractor, PluginResolver, PluginSearch, PluginUploader,
};
pub use grants::Grants;
pub use host::State;
pub use lifecycle::{Booted, Error, Lifecycle};
pub use runtime::{Call, Limits, Plugin, Runtime};
pub use source::{Entry, GITHUB_API, Market, OFFICIAL, Source, Sources, unpack};
