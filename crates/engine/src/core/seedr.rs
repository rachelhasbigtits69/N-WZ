//! `/seedrlink` and the Seedr account panel on the caller's own settings. `seedr_links`: direct torrent file links;
//! `seedr_details`: account lines; `seedr_clear`: empties the account's storage.

use std::sync::Arc;

use rmlx_types::{Accept, Actor, ChatRef, Link, TaskError};

use super::{Core, CoreError};

const SEEDR: &str = "seedr";

impl Core {
    pub async fn seedr_links(
        &self,
        actor: &Actor,
        chat: Option<ChatRef>,
        link: &str,
        progress: &(dyn Fn(String) + Send + Sync),
    ) -> Result<Vec<Link>, CoreError> {
        self.check(actor, self.op("seedr_link")?, None, chat).await?;
        let provider = self.seedr_links.as_ref().ok_or_else(unavailable)?;
        let settings = self.config.user(actor.user).await?;
        provider.links(link, &settings, progress).await.map_err(CoreError::Upload)
    }

    pub async fn seedr_details(
        &self,
        actor: &Actor,
        chat: Option<ChatRef>,
    ) -> Result<Vec<(String, String)>, CoreError> {
        self.check(actor, self.op("seedr_link")?, None, chat).await?;
        let settings = self.config.user(actor.user).await?;
        self.account()?.details(&settings).await.map_err(CoreError::Upload)
    }

    pub async fn seedr_clear(&self, actor: &Actor, chat: Option<ChatRef>) -> Result<(u32, u32), CoreError> {
        self.check(actor, self.op("seedr_link")?, None, chat).await?;
        let settings = self.config.user(actor.user).await?;
        self.account()?.clear(&settings).await.map_err(CoreError::Upload)
    }

    fn account(&self) -> Result<Arc<dyn rmlx_types::Account>, CoreError> {
        Ok(self.accounts.pick(Some(SEEDR), |_| Accept::Yes(1))?)
    }
}

fn unavailable() -> CoreError {
    CoreError::Upload(TaskError::failed("core.unavailable", "seedr isn't built in"))
}
