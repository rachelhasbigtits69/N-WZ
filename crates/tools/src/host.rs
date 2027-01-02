//! What the binary hands each built-in provider's constructor. `Host`: data folder and settings; `Daemon`: builds and
//! registers a daemon supervisor.

use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;

use rmlx_types::Settings;

use crate::registry::Registry;
use crate::supervisor::{Spec, Supervisor};

pub type Daemon = Arc<dyn Fn(Spec) -> Arc<Supervisor> + Send + Sync>;

#[derive(Clone)]
pub struct Host {
    pub tools: Arc<Registry>,
    pub data: PathBuf,
    pub settings: Arc<dyn Settings>,
    pub daemon: Daemon,
}

impl fmt::Debug for Host {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Host").field("tools", &self.tools).field("data", &self.data).finish_non_exhaustive()
    }
}
