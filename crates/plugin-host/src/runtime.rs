//! The wasmtime engine and plugin loading. `Runtime`: creates the engine only when first needed; `with_complete`: adds
//! the bot's AI; `compile`: fills the precompiled cache and links; `load`: a `Plugin` with the owner's grants.

mod cache;
mod call;
mod engine;
mod limits;

use std::fmt;
use std::path::Path;
use std::sync::{Arc, OnceLock};

pub use call::{Call, Plugin};
pub use limits::Limits;
pub(crate) use limits::{Log, MemoryCap};
use rmlx_plugin_api::manifest::{Manifest, PluginKind};
use rmlx_store::Store;
use rmlx_tools::registry::Registry;
use rmlx_types::Complete;
use wasmtime::Engine;
use wasmtime::component::{InstancePre, Linker};

use crate::grants::Grants;
use crate::host::{self, Shared, State};

pub const WASM: &str = "plugin.wasm";
pub(crate) const DATA: &str = "data";
const QUICK_CALLS: usize = 2;

pub struct Runtime {
    engine: OnceLock<Engine>,
    store: Arc<dyn Store>,
    tools: Arc<Registry>,
    complete: Option<Arc<dyn Complete>>,
}

impl Runtime {
    #[must_use]
    pub fn new(store: Arc<dyn Store>, tools: Arc<Registry>) -> Self {
        Self { engine: OnceLock::new(), store, tools, complete: None }
    }

    #[must_use]
    pub fn with_complete(mut self, complete: Arc<dyn Complete>) -> Self {
        self.complete = Some(complete);
        self
    }

    fn engine(&self) -> wasmtime::Result<&Engine> {
        if let Some(engine) = self.engine.get() {
            return Ok(engine);
        }
        let engine = engine::new()?;
        Ok(self.engine.get_or_init(|| engine))
    }

    pub fn compile(&self, folder: &Path, kind: PluginKind) -> wasmtime::Result<()> {
        self.link(folder, kind).map(drop)
    }

    fn link(&self, folder: &Path, kind: PluginKind) -> wasmtime::Result<InstancePre<State>> {
        let engine = self.engine()?;
        let component = cache::load(engine, folder)?;
        let mut linker = Linker::new(engine);
        host::link(&mut linker, kind)?;
        linker.instantiate_pre(&component)
    }

    pub fn load(&self, folder: &Path, manifest: Manifest, grants: Grants, limits: Limits) -> wasmtime::Result<Plugin> {
        let pre = self.link(folder, manifest.kind)?;
        let net = rmlx_net::Client::for_plugin(grants.net(), true)?;
        let net_unfollowed = rmlx_net::Client::for_plugin(grants.net(), false)?;
        let log = Log::new(&manifest.name);
        let (calls, quick) = (tokio::sync::Semaphore::new(limits.calls), tokio::sync::Semaphore::new(QUICK_CALLS));
        let (data, store, tools) = (folder.join(DATA), Arc::clone(&self.store), Arc::clone(&self.tools));
        let (kv, complete) = (tokio::sync::Mutex::new(None), self.complete.clone());
        let shared = Shared {
            manifest,
            grants,
            limits,
            net,
            net_unfollowed,
            log,
            calls,
            quick,
            data,
            store,
            tools,
            kv,
            complete,
        };
        Ok(Plugin::new(self.engine()?.clone(), pre, Arc::new(shared)))
    }
}

impl fmt::Debug for Runtime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Runtime").field("engine", &self.engine.get().is_some()).finish()
    }
}
