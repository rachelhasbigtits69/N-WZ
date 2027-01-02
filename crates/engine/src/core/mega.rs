//! The MEGA panel's account details on the caller's own settings. `mega_details`: label and value pairs.

use rmlx_types::{Accept, Actor, ChatRef};

use super::{Core, CoreError};

impl Core {
    pub async fn mega_details(&self, actor: &Actor, chat: Option<ChatRef>) -> Result<Vec<(String, String)>, CoreError> {
        self.check(actor, &self.ops.get_user_setting, None, chat).await?;
        let settings = self.config.user(actor.user).await?;
        let account = self.accounts.pick(Some("mega"), |_| Accept::Yes(1))?;
        account.details(&settings).await.map_err(CoreError::Upload)
    }
}
