//! `/count`, `/del`, `/list`, `/gdclean` and folder pickers, held to the borrowed-authority rule. `remote_count`,
//! `remote_browse`, `remote_search`, `remote_delete`, `remote_clean`: the operations; `ready`: door, rule and
//! provider; `tool_ctx`: a context for no task.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

use rmlx_types::{
    Accept, Actor, ChatRef, Count, Entry, EntryKind, Progress, Remote, RemoteQuery, RemoteRef, Role, Settings, TaskCtx,
    TaskId, UserId,
};
use tokio_util::sync::CancellationToken;

use super::{Core, CoreError};
use crate::access::borrowed;
use crate::access::gates::switches;
use crate::runtime::files::StoredFiles;

impl Core {
    pub async fn remote_count(
        &self,
        actor: &Actor,
        chat: Option<ChatRef>,
        mut target: RemoteRef,
    ) -> Result<Count, CoreError> {
        let (_, settings, provider) = self.ready(actor, chat, "remote_read", &mut target).await?;
        let (ctx, gone) = self.tool_ctx(actor.user, settings);
        let counted = provider.count(&target, &ctx).await;
        let _ = tokio::fs::remove_dir_all(&gone).await;
        counted.map_err(CoreError::Upload)
    }

    pub async fn remote_browse(
        &self,
        actor: &Actor,
        chat: Option<ChatRef>,
        mut folder: RemoteRef,
        kind: EntryKind,
    ) -> Result<Vec<Entry>, CoreError> {
        let (role, settings, provider) = self.ready(actor, chat, "remote_read", &mut folder).await?;
        let (ctx, gone) = self.tool_ctx(actor.user, settings);
        let entries = provider.browse(&folder, kind, role, &ctx).await;
        let _ = tokio::fs::remove_dir_all(&gone).await;
        entries.map_err(CoreError::Upload)
    }

    pub async fn remote_search(
        &self,
        actor: &Actor,
        chat: Option<ChatRef>,
        mut query: RemoteQuery,
    ) -> Result<Vec<Entry>, CoreError> {
        let mut drive = RemoteRef::Drive(std::mem::take(&mut query.drive));
        let (_, settings, provider) = self.ready(actor, chat, "remote_read", &mut drive).await?;
        if let RemoteRef::Drive(id) = drive {
            query.drive = id;
        }
        let (ctx, gone) = self.tool_ctx(actor.user, settings);
        let entries = provider.search(&query, &ctx).await;
        let _ = tokio::fs::remove_dir_all(&gone).await;
        entries.map_err(CoreError::Upload)
    }

    pub async fn remote_delete(
        &self,
        actor: &Actor,
        chat: Option<ChatRef>,
        target: RemoteRef,
    ) -> Result<(), CoreError> {
        self.delete(actor, chat, "remote_delete", target).await
    }

    pub async fn remote_clean(&self, actor: &Actor, chat: Option<ChatRef>, entry: RemoteRef) -> Result<(), CoreError> {
        self.delete(actor, chat, "remote_clean", entry).await
    }

    async fn delete(
        &self,
        actor: &Actor,
        chat: Option<ChatRef>,
        op: &'static str,
        mut target: RemoteRef,
    ) -> Result<(), CoreError> {
        let (_, settings, provider) = self.ready(actor, chat, op, &mut target).await?;
        let (ctx, gone) = self.tool_ctx(actor.user, settings);
        let deleted = provider.delete(&target, &ctx).await;
        let _ = tokio::fs::remove_dir_all(&gone).await;
        deleted.map_err(CoreError::Upload)
    }

    async fn ready(
        &self,
        actor: &Actor,
        chat: Option<ChatRef>,
        op: &'static str,
        target: &mut RemoteRef,
    ) -> Result<(Role, Arc<dyn Settings>, Arc<dyn Remote>), CoreError> {
        let role = self.check(actor, self.op(op)?, None, chat).await?;
        let settings = Arc::new(self.config.user(actor.user).await?);
        let service = match target {
            RemoteRef::Drive(_) => "gdrive",
            RemoteRef::Rclone(_) => "rclone",
        };
        switches::command(service, &*settings).map_err(CoreError::Refused)?;
        borrowed::remote(target, role, &*settings).map_err(CoreError::Refused)?;
        let provider = self.remotes.pick(None, |r| if r.accepts(target) { Accept::Yes(1) } else { Accept::No })?;
        Ok((role, settings, provider))
    }

    pub(super) fn tool_ctx(&self, user: UserId, settings: Arc<dyn Settings>) -> (TaskCtx, PathBuf) {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let folder = self.tasks.downloads.join(format!("remote-{}", NEXT.fetch_add(1, Relaxed)));
        let files = StoredFiles { store: Arc::clone(&self.tasks.store), owner: user, folder: folder.clone() };
        let ctx = TaskCtx {
            id: TaskId(0),
            progress: Arc::new(Progress::default()),
            cancel: CancellationToken::new(),
            folder: folder.clone(),
            settings,
            asker: Arc::clone(&self.tasks.prompts) as _,
            files: Arc::new(files),
            leech: None,
            media: None,
            prober: None,
            sessions: None,
        };
        (ctx, folder)
    }
}
