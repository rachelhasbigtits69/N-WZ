//! The Seedr account panel. `SeedrAccount::connect`: the caller's account, else the bot's; `details`: space used;
//! `clear`: deletes every torrent and folder; `id_text`: an entry's non-empty id.

use std::sync::Arc;

use async_trait::async_trait;
use rmlx_tools::Host;
use rmlx_types::{Account, Provider, Settings, TaskError, readable};
use serde_json::Value;

use crate::client::{Client, Http, Transport, credentials};

struct SeedrAccount {
    bot: Arc<dyn Settings>,
    transport: Arc<dyn Transport>,
}

impl SeedrAccount {
    fn new(bot: Arc<dyn Settings>, transport: Arc<dyn Transport>) -> Self {
        Self { bot, transport }
    }

    #[cfg(test)]
    fn with(bot: Arc<dyn Settings>, transport: Arc<dyn Transport>) -> Self {
        Self::new(bot, transport)
    }

    async fn connect(&self, settings: &dyn Settings) -> Result<Client, TaskError> {
        let (email, password) = credentials(settings, &*self.bot)?;
        Client::connect(Arc::clone(&self.transport), &email, &password).await.map_err(TaskError::from)
    }
}

pub(crate) fn account(host: &Host) -> Arc<dyn Account> {
    Arc::new(SeedrAccount::new(host.settings.clone(), Arc::new(Http::new())))
}

impl Provider for SeedrAccount {
    fn id(&self) -> &str {
        "seedr"
    }
}

#[async_trait]
impl Account for SeedrAccount {
    async fn details(&self, settings: &dyn Settings) -> Result<Vec<(String, String)>, TaskError> {
        let client = self.connect(settings).await?;
        let (max, used) = client.space().await?;
        Ok(vec![("Seedr Space".into(), format!("{} / {}", readable::size(used), readable::size(max)))])
    }

    async fn clear(&self, settings: &dyn Settings) -> Result<(u32, u32), TaskError> {
        let client = self.connect(settings).await?;
        let answer = client.list("0").await?;
        let none = Vec::new();
        let torrents = answer.get("torrents").and_then(Value::as_array).unwrap_or(&none);
        let mut removed = 0;
        for torrent in torrents {
            if let Some(id) = id_text(torrent, &["id", "user_torrent_id"])
                && client.delete("torrent", &id).await.is_ok()
            {
                removed += 1;
            }
        }
        let folders = answer.get("folders").and_then(Value::as_array).unwrap_or(&none);
        let mut cleared = 0;
        for folder in folders {
            if let Some(id) = id_text(folder, &["id"])
                && client.delete("folder", &id).await.is_ok()
            {
                cleared += 1;
            }
        }
        Ok((removed, cleared))
    }
}

fn id_text(entry: &Value, keys: &[&str]) -> Option<String> {
    keys.iter().find_map(|key| match entry.get(*key) {
        Some(Value::Number(number)) if number.as_f64() != Some(0.0) => Some(number.to_string()),
        Some(Value::String(text)) if !text.is_empty() => Some(text.clone()),
        _ => None,
    })
}

#[cfg(test)]
mod tests;
