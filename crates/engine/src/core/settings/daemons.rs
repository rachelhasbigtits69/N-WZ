//! Daemon options through the door. `daemon_options`, `sync_daemon`: owner only; `apply_options`: hands a changed
//! or reset setting to the running daemon; `daemon_of`: the daemon a setting belongs to. A switched-off one is refused.

use rmlx_types::{Accept, Actor, ChatRef, OptionValue, Role};
use tracing::warn;

use crate::access::auth::AuthError;
use crate::access::gates::switches;
use crate::core::{Core, CoreError};
use crate::registry::RegistryError;

impl Core {
    pub async fn daemon_options(
        &self,
        actor: &Actor,
        chat: Option<ChatRef>,
        daemon: &str,
    ) -> Result<Vec<(String, String)>, CoreError> {
        let role = self.check(actor, &self.ops.set_bot_setting, None, chat).await?;
        if role < Role::Owner {
            return self.refused(actor, "daemon_options", None, Err(AuthError::Needs(Role::Owner).into())).await;
        }
        switches::command(daemon, &*self.config).map_err(CoreError::Refused)?;
        let downloader = self.downloaders.pick(Some(daemon), |_| Accept::Yes(0))?;
        let options = downloader.daemon_options().ok_or_else(|| RegistryError::Unavailable(daemon.into()))?;
        options.current().await.map_err(CoreError::Upload)
    }

    pub async fn sync_daemon(&self, actor: &Actor, chat: Option<ChatRef>, daemon: &str) -> Result<(), CoreError> {
        let role = self.check(actor, &self.ops.set_bot_setting, None, chat).await?;
        if role < Role::Owner {
            return self.refused(actor, "sync_daemon", None, Err(AuthError::Needs(Role::Owner).into())).await;
        }
        switches::command(daemon, &*self.config).map_err(CoreError::Refused)?;
        let downloader = self.downloaders.pick(Some(daemon), |_| Accept::Yes(0))?;
        let options = downloader.daemon_options().ok_or_else(|| RegistryError::Unavailable(daemon.into()))?;
        options.sync().await.map_err(CoreError::Upload)
    }

    pub(super) async fn apply_options(&self, daemon: &str, value: Option<OptionValue>) {
        if switches::command(daemon, &*self.config).is_err() {
            return;
        }
        let Ok(downloader) = self.downloaders.pick(Some(daemon), |_| Accept::Yes(0)) else { return };
        let Some(options) = downloader.daemon_options() else { return };
        let pairs: Vec<(String, String)> = match value {
            Some(OptionValue::List(items)) => items
                .iter()
                .filter_map(|i| match i {
                    OptionValue::Str(pair) => pair.split_once('=').map(|(k, v)| (k.trim().into(), v.trim().into())),
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        };
        if let Err(error) = options.apply(&pairs).await {
            warn!(daemon, %error, "the new options weren't applied to the running daemon");
        }
    }
}

pub(super) fn daemon_of(key: &str) -> Option<&'static str> {
    match key {
        "ARIA2C_OPTIONS" => Some("aria2"),
        "QBIT_OPTIONS" => Some("qbittorrent"),
        "SABNZBD_OPTIONS" => Some("sabnzbd"),
        _ => None,
    }
}
