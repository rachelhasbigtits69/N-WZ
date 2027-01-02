//! Breaks the AI and core cycle: stand-ins go out first and answer once `build` runs. `Parts`: `advisor`, `complete`,
//! `build`; the caller must keep the built assistant alive, since stand-ins hold it weakly.

use std::sync::Arc;

use rmlx_engine::config::i18n::I18n;
use rmlx_engine::core::Core;
use rmlx_types::{Advisor, Assistant, Complete};
use tokio_util::sync::CancellationToken;

#[derive(Default)]
pub struct Parts {
    #[cfg(feature = "ai")]
    names: Arc<rmlx_ai::names::Names>,
    #[cfg(feature = "ai")]
    complete: Arc<rmlx_ai::complete::Later>,
}

#[cfg(feature = "ai")]
impl Parts {
    pub fn advisor(&self) -> Arc<dyn Advisor> {
        Arc::clone(&self.names) as Arc<dyn Advisor>
    }

    #[cfg_attr(not(feature = "plugins"), allow(dead_code, reason = "only plugins ask for it"))]
    pub fn complete(&self) -> Option<Arc<dyn Complete>> {
        Some(Arc::clone(&self.complete) as Arc<dyn Complete>)
    }

    pub fn build(self, core: &Arc<Core>, i18n: Arc<I18n>, stop: &CancellationToken) -> Option<Arc<dyn Assistant>> {
        use rmlx_ai::assistant::{Ai, providers};
        use rmlx_engine::clock::SystemClock;

        let ai = Arc::new(Ai::new(Arc::clone(core), i18n, Arc::new(SystemClock), providers(), stop.clone()));
        self.names.set(&ai);
        self.complete.set(&ai);
        Some(ai)
    }
}

#[cfg(not(feature = "ai"))]
impl Parts {
    pub fn advisor(&self) -> Arc<dyn Advisor> {
        Arc::new(rmlx_engine::runtime::pipeline::NoAdvisor)
    }

    #[cfg_attr(not(feature = "plugins"), allow(dead_code, reason = "only plugins ask for it"))]
    pub fn complete(&self) -> Option<Arc<dyn Complete>> {
        None
    }

    pub fn build(self, _: &Arc<Core>, _: Arc<I18n>, _: &CancellationToken) -> Option<Arc<dyn Assistant>> {
        None
    }
}
