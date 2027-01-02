// The plugin WIT package and Rust guest SDK. `world!`: generates each world's module and export macro over shared
// imports; `Error::failed`: a user-facing i18n error. A WIT change bumps the version by compatibility; while major is
// 0, every minor breaks.

#![doc = include_str!("../README.md")]

#[cfg(any(doc, doctest))]
pub mod guide;
#[cfg(feature = "host")]
pub mod host;
#[cfg(feature = "manifest")]
pub mod manifest;

/// Turns a link to a site into something the bot can download.
///
/// Implement [`Guest`](resolver::Guest) and export it with `export_resolver!`. The
/// [guide](guide::resolver) has a whole plugin.
#[allow(clippy::too_many_arguments, reason = "the generated export glue takes the lowered arguments")]
pub mod resolver {
    wit_bindgen::generate!({
        path: "wit",
        world: "resolver",
        pub_export_macro: true,
        export_macro_name: "export_resolver",
        default_bindings_module: "rmlx_plugin_api::resolver",
    });
}

pub mod http;
pub mod kv;
pub mod markup;

#[doc(inline)]
pub use resolver::rmlx::plugin::{config, fs, log, run, task, types};

impl types::Error {
    /// The usual error: [`Failed`](types::ErrorKind::Failed), without `args`.
    ///
    /// `key` names one of the bot's texts; `"plugin_failed"` is the one to use. `detail` says what went wrong. It goes
    /// to the bot's log and, for resolvers and uploaders, to the user: see the [guide](guide::errors).
    ///
    /// ```rust
    /// use rmlx_plugin_api::types::Error;
    ///
    /// let size = "12 MB".parse::<u64>().map_err(|e| Error::failed("plugin_failed", e));
    /// assert_eq!(size.unwrap_err().detail, "invalid digit found in string");
    /// ```
    pub fn failed(key: &str, detail: impl std::fmt::Display) -> Self {
        Self { kind: types::ErrorKind::Failed, key: key.into(), args: Vec::new(), detail: detail.to_string() }
    }
}

macro_rules! world {
    ($(#[$doc:meta])* $module:ident, $world:literal, $export:literal, $bindings:literal $(, $task:literal)?) => {
        $(#[$doc])*
        #[allow(clippy::too_many_arguments, reason = "the generated export glue takes the lowered arguments")]
        pub mod $module {
            wit_bindgen::generate!({
                path: "wit",
                world: $world,
                pub_export_macro: true,
                export_macro_name: $export,
                default_bindings_module: $bindings,
                with: {
                    "rmlx:plugin/types@0.3.1": crate::types,
                    "rmlx:plugin/http@0.3.1": crate::http,
                    "rmlx:plugin/run@0.3.1": crate::run,
                    "rmlx:plugin/fs@0.3.1": crate::fs,
                    "rmlx:plugin/kv@0.3.1": crate::kv,
                    "rmlx:plugin/config@0.3.1": crate::config,
                    "rmlx:plugin/log@0.3.1": crate::log,
                    $($task: crate::task,)?
                },
            });
        }
    };
}

world!(
    /// Adds commands to the bot, with replies and buttons.
    ///
    /// Implement [`Guest`](command::Guest) and export it with `export_command!`. The
    /// [guide](guide::command) has a whole plugin.
    command,
    "command",
    "export_command",
    "rmlx_plugin_api::command"
);

#[doc(inline)]
pub use command::rmlx::plugin::ai;
world!(
    /// Adds a source to `/search`.
    ///
    /// Implement [`Guest`](search::Guest) and export it with `export_search!`. The
    /// [guide](guide::search) has a whole plugin.
    search,
    "search",
    "export_search",
    "rmlx_plugin_api::search"
);
world!(
    /// Sends a task's files to a host.
    ///
    /// Implement [`Guest`](uploader::Guest) and export it with `export_uploader!`. The
    /// [guide](guide::uploader) has a whole plugin.
    uploader,
    "uploader",
    "export_uploader",
    "rmlx_plugin_api::uploader",
    "rmlx:plugin/task@0.3.1"
);
world!(
    /// Unpacks archives.
    ///
    /// Implement [`Guest`](extractor::Guest) and export it with `export_extractor!`. The
    /// [guide](guide::extractor) has a whole plugin.
    extractor,
    "extractor",
    "export_extractor",
    "rmlx_plugin_api::extractor",
    "rmlx:plugin/task@0.3.1"
);
world!(
    /// Packs files into an archive.
    ///
    /// Implement [`Guest`](compressor::Guest) and export it with `export_compressor!`. The
    /// [guide](guide::compressor) has a whole plugin.
    compressor,
    "compressor",
    "export_compressor",
    "rmlx_plugin_api::compressor",
    "rmlx:plugin/task@0.3.1"
);
world!(
    /// Downloads a source into the task folder itself. A [`resolver`] is nearly always the better choice.
    ///
    /// Implement [`Guest`](downloader::Guest) and export it with `export_downloader!`. The
    /// [guide](guide::downloader) has a whole plugin.
    downloader,
    "downloader",
    "export_downloader",
    "rmlx_plugin_api::downloader",
    "rmlx:plugin/task@0.3.1"
);
