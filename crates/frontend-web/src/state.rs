//! The state every handler shares. `Web`: core, clock and optional streamer, media, daemon UIs and AI; `Host`: the
//! process facts and restart the panel uses.

use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;

use rmlx_engine::clock::Clock;
use rmlx_engine::core::Core;
use rmlx_engine::stats::Sampler;
use rmlx_types::{Assistant, DaemonUi, StreamProbe, Streamer};
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone, Default)]
pub struct Host {
    pub sampler: Option<Arc<Sampler>>,
    pub restart: CancellationToken,
    pub data: PathBuf,
    pub telegram: bool,
}

#[derive(Clone)]
pub struct Web {
    pub core: Arc<Core>,
    pub streamer: Option<Arc<dyn Streamer>>,
    pub probe: Option<Arc<dyn StreamProbe>>,
    pub daemons: Vec<Arc<dyn DaemonUi>>,
    pub assistant: Option<Arc<dyn Assistant>>,
    pub clock: Arc<dyn Clock>,
    pub host: Host,
    pub name: Arc<str>,
    pub(crate) player: Arc<crate::player::cache::Caches>,
    pub(crate) turns: Arc<crate::ai::turns::Turns>,
}

impl Web {
    #[must_use]
    pub fn new(core: Arc<Core>, clock: Arc<dyn Clock>, name: &str) -> Self {
        let name = name.trim();
        Self {
            core,
            streamer: None,
            probe: None,
            daemons: Vec::new(),
            assistant: None,
            host: Host::default(),
            clock,
            player: Arc::default(),
            turns: Arc::default(),
            name: (if name.is_empty() { "RMLX" } else { name }).into(),
        }
    }
}

impl fmt::Debug for Web {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Web").field("core", &self.core).finish_non_exhaustive()
    }
}
