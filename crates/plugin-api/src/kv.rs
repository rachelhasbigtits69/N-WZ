// JSON helpers over the plugin `kv` import: `get_json`, `set_json`.

//! Small saved values, by key. They need no permission.
//!
//! ```rust,no_run
//! use rmlx_plugin_api::kv;
//! use rmlx_plugin_api::types::Error;
//!
//! fn count() -> Result<u64, Error> {
//!     let runs = kv::get_json::<u64>("runs")?.unwrap_or(0) + 1;
//!     kv::set_json("runs", &runs)?;
//!     Ok(runs)
//! }
//! ```
//!
//! See the [guide's page about settings and saved values](crate::guide::settings).

use serde::Serialize;
use serde::de::DeserializeOwned;

#[doc(inline)]
pub use crate::resolver::rmlx::plugin::kv::*;

/// Reads a value saved with [`set_json`]. `None` when there is none.
///
/// # Errors
///
/// [`get`]'s, and a value that isn't JSON of this type, as after an update that changed the type.
pub fn get_json<T: DeserializeOwned>(key: &str) -> Result<Option<T>, Error> {
    get(key)?.map(|text| serde_json::from_str(&text).map_err(|e| Error::failed("plugin_failed", e))).transpose()
}

/// Saves a value as JSON.
///
/// # Errors
///
/// [`set`]'s, and a value that JSON can't hold, such as a map whose keys aren't text.
pub fn set_json<T: Serialize>(key: &str, value: &T) -> Result<(), Error> {
    set(key, &serde_json::to_string(value).map_err(|e| Error::failed("plugin_failed", e))?)
}
