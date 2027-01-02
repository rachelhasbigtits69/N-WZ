//! `/restart update` through the door, owner only. `with_updater`: attaches the self-updater; `update_check`: whether
//! a newer signed release exists; `update_install`: installs it.

use std::sync::Arc;

use rmlx_types::{Actor, ChatRef, Check, UpdateError, Updater};

use super::{Core, CoreError, FrontendOp};

const NO_SOURCE: &str = "update.no_source";

impl Core {
    #[must_use]
    pub fn with_updater(mut self, updater: Arc<dyn Updater>) -> Self {
        self.updater = Some(updater);
        self
    }

    pub async fn update_check(&self, actor: &Actor, chat: Option<ChatRef>) -> Result<Check, CoreError> {
        self.allow(actor, chat, FrontendOp::Update).await?;
        match self.updater.as_deref() {
            Some(updater) => Ok(updater.check().await?),
            None => Ok(Check::Off(NO_SOURCE)),
        }
    }

    pub async fn update_install(&self, actor: &Actor, chat: Option<ChatRef>, version: &str) -> Result<(), CoreError> {
        self.allow(actor, chat, FrontendOp::Update).await?;
        let updater = self.updater.as_deref().ok_or(UpdateError::Off(NO_SOURCE))?;
        Ok(updater.install(version).await?)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use rmlx_testkit::FakeUpdater;
    use rmlx_types::{Check, Updater};

    use crate::core::CoreError;
    use crate::core::tests::{OWNER, SUDO, actor, setup, setup_with};

    #[tokio::test]
    async fn update_is_the_owners_and_a_container_hears_so_with_update_url_unset() {
        let s = setup().await;
        assert_eq!(s.core.update_check(&actor(OWNER), None).await.unwrap(), Check::Off("update.no_source"));

        let fake = Arc::new(FakeUpdater::new(Check::Off("update.in_container")));
        let updater: Arc<dyn Updater> = fake.clone();
        let core = s.core.with_updater(updater);
        assert!(matches!(core.update_check(&actor(SUDO), None).await, Err(CoreError::Auth(_))));
        assert_eq!(fake.checks(), 0, "the fake was not asked");
        assert_eq!(core.update_check(&actor(OWNER), None).await.unwrap(), Check::Off("update.in_container"));

        let s = setup_with("UPDATE_URL = \"https://releases.example/rmlx\"").await;
        let fake = Arc::new(FakeUpdater::new(Check::Available("9.0.0".into())));
        let updater: Arc<dyn Updater> = fake.clone();
        let core = s.core.with_updater(updater);
        assert!(matches!(core.update_install(&actor(SUDO), None, "9.0.0").await, Err(CoreError::Auth(_))));
        assert_eq!(core.update_check(&actor(OWNER), None).await.unwrap(), Check::Available("9.0.0".into()));
        core.update_install(&actor(OWNER), None, "9.0.0").await.unwrap();
        assert_eq!(fake.installed(), vec!["9.0.0".to_owned()]);
    }
}
