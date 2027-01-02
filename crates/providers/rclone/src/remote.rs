//! rclone's `Remote`, used only for browsing. `browse`: lists a folder; `count`, `delete` and `search` refuse.

mod browse;

use std::path::PathBuf;
use std::sync::Arc;

use async_trait::async_trait;
use rmlx_tools::Host;
use rmlx_types::{Count, Entry, EntryKind, Provider, Remote, RemoteQuery, RemoteRef, Role, TaskCtx, TaskError};

pub(crate) fn remote(host: &Host) -> Arc<dyn Remote> {
    Arc::new(RcloneRemote::new(host.tools.find("rclone").unwrap_or_else(|| "rclone".into())))
}

#[derive(Debug, Clone)]
pub struct RcloneRemote {
    program: PathBuf,
}

impl RcloneRemote {
    #[must_use]
    pub fn new(program: PathBuf) -> Self {
        Self { program }
    }
}

impl Provider for RcloneRemote {
    fn id(&self) -> &str {
        "rclone"
    }

    fn requires(&self) -> &[&str] {
        &["rclone"]
    }
}

#[async_trait]
impl Remote for RcloneRemote {
    fn accepts(&self, target: &RemoteRef) -> bool {
        matches!(target, RemoteRef::Rclone(_))
    }

    async fn count(&self, _: &RemoteRef, _: &TaskCtx) -> Result<Count, TaskError> {
        Err(TaskError::failed("registry.unsupported", "rclone has no count tool"))
    }

    async fn delete(&self, _: &RemoteRef, _: &TaskCtx) -> Result<(), TaskError> {
        Err(TaskError::failed("registry.unsupported", "rclone has no delete tool"))
    }

    async fn search(&self, _: &RemoteQuery, _: &TaskCtx) -> Result<Vec<Entry>, TaskError> {
        Err(TaskError::failed("registry.unsupported", "rclone has no search tool"))
    }

    async fn browse(
        &self,
        folder: &RemoteRef,
        kind: EntryKind,
        role: Role,
        ctx: &TaskCtx,
    ) -> Result<Vec<Entry>, TaskError> {
        match folder {
            RemoteRef::Rclone(path) => browse::browse(self, path, kind, role, ctx).await,
            RemoteRef::Drive(_) => Err(TaskError::failed("registry.unsupported", "not an rclone path")),
        }
    }
}
