//! Drive's `Remote` for count, delete, search and browse. `DriveRemote::drive`: builds the client; `mtp:` reads only
//! the caller's own token, never the bot's.

mod browse;
mod count;
mod delete;
mod search;

use std::sync::Arc;

use async_trait::async_trait;
use rmlx_net::Client;
use rmlx_tools::Host;
use rmlx_types::{
    Authority, Count, Entry, EntryKind, OptionValue, Provider, Remote, RemoteQuery, RemoteRef, Role, TaskCtx,
    TaskError, UserId,
};

use crate::api::{API, Drive};
use crate::auth::{Auth, Route};

pub(crate) fn remote(host: &Host) -> Arc<dyn Remote> {
    let allow_private = host.settings.get("ALLOW_PRIVATE_URLS") == Some(OptionValue::Bool(true));
    Arc::new(DriveRemote::new(allow_private))
}

#[derive(Debug, Clone)]
pub struct DriveRemote {
    allow_private_urls: bool,
    api: String,
}

impl DriveRemote {
    #[must_use]
    pub fn new(allow_private_urls: bool) -> Self {
        Self { allow_private_urls, api: API.to_owned() }
    }

    #[must_use]
    pub fn api(self, origin: &str) -> Self {
        Self { api: origin.to_owned(), ..self }
    }

    pub(crate) async fn drive(&self, route: Route, ctx: &TaskCtx) -> Result<Drive, TaskError> {
        let http = Client::guarded(Role::User, self.allow_private_urls)
            .map_err(|e| TaskError::failed("core.unavailable", e.to_string()))?;
        let authority =
            if route == Route::Own { Authority { owner_cloud: false, ..Authority::ALL } } else { Authority::ALL };
        let auth = Auth::load(route, ctx, authority, UserId(0)).await?;
        Ok(Drive::new(http, &self.api, auth))
    }
}

impl Provider for DriveRemote {
    fn id(&self) -> &str {
        "gdrive"
    }
}

#[async_trait]
impl Remote for DriveRemote {
    fn accepts(&self, target: &RemoteRef) -> bool {
        matches!(target, RemoteRef::Drive(_))
    }

    async fn count(&self, target: &RemoteRef, ctx: &TaskCtx) -> Result<Count, TaskError> {
        match target {
            RemoteRef::Drive(link) => count::count(self, link, ctx).await,
            RemoteRef::Rclone(_) => Err(TaskError::failed("registry.unsupported", "not a Drive link")),
        }
    }

    async fn delete(&self, target: &RemoteRef, ctx: &TaskCtx) -> Result<(), TaskError> {
        match target {
            RemoteRef::Drive(link) => delete::delete(self, link, ctx).await,
            RemoteRef::Rclone(_) => Err(TaskError::failed("registry.unsupported", "not a Drive link")),
        }
    }

    async fn search(&self, query: &RemoteQuery, ctx: &TaskCtx) -> Result<Vec<Entry>, TaskError> {
        search::search(self, query, ctx).await
    }

    async fn browse(
        &self,
        folder: &RemoteRef,
        kind: EntryKind,
        _: Role,
        ctx: &TaskCtx,
    ) -> Result<Vec<Entry>, TaskError> {
        match folder {
            RemoteRef::Drive(link) => browse::browse(self, link, kind, ctx).await,
            RemoteRef::Rclone(_) => Err(TaskError::failed("registry.unsupported", "not a Drive link")),
        }
    }
}
