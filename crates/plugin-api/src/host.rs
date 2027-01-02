// Host-side wasmtime bindings for every plugin world. `resolver`: holds the shared interfaces; `command`: adds `ai`;
// `world!`: generates each other world's module reusing them. Imports are async and may trap.

//! The bot's side of the interface: wasmtime bindings for the bot and the test kit. **A plugin never uses this.** Needs
//! the `host` feature.
//!
//! Each kind of plugin has a module with a `<Kind>Pre` to start it and call its exports. Whoever runs a plugin
//! implements the `Host` trait of each interface, whose calls are async and may trap. The records and functions are the
//! ones documented at the [crate's root](crate).

/// Bindings for a resolver plugin, and the interfaces that all kinds share.
pub mod resolver {
    wasmtime::component::bindgen!({
        path: "wit",
        world: "resolver",
        imports: { default: async | trappable },
        exports: { default: async },
    });
}

#[doc(inline)]
pub use resolver::rmlx::plugin::{config, fs, http, kv, log, run, task, types};

macro_rules! world {
    ($(#[$doc:meta])* $module:ident, $world:literal) => {
        $(#[$doc])*
        pub mod $module {
            wasmtime::component::bindgen!({
                path: "wit",
                world: $world,
                imports: { default: async | trappable },
                exports: { default: async },
                with: { "rmlx:plugin": super::resolver::rmlx::plugin },
            });
        }
    };
}

/// Bindings for a command plugin, and the `ai` interface.
pub mod command {
    wasmtime::component::bindgen!({
        path: "wit",
        world: "command",
        imports: { default: async | trappable },
        exports: { default: async },
        with: {
            "rmlx:plugin/types": super::resolver::rmlx::plugin::types,
            "rmlx:plugin/http": super::resolver::rmlx::plugin::http,
            "rmlx:plugin/run": super::resolver::rmlx::plugin::run,
            "rmlx:plugin/fs": super::resolver::rmlx::plugin::fs,
            "rmlx:plugin/kv": super::resolver::rmlx::plugin::kv,
            "rmlx:plugin/config": super::resolver::rmlx::plugin::config,
            "rmlx:plugin/log": super::resolver::rmlx::plugin::log,
        },
    });
}

#[doc(inline)]
pub use command::rmlx::plugin::ai;

world!(
    /// Bindings for a search plugin.
    search,
    "search"
);
world!(
    /// Bindings for an uploader plugin.
    uploader,
    "uploader"
);
world!(
    /// Bindings for an extractor plugin.
    extractor,
    "extractor"
);
world!(
    /// Bindings for a compressor plugin.
    compressor,
    "compressor"
);
world!(
    /// Bindings for a downloader plugin.
    downloader,
    "downloader"
);
