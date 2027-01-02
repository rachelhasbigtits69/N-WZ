//! qBittorrent's live preferences for the `/bsetting` editor. `current`, `apply`: read and set them, leaving out
//! refused names so the WebUI password is never shown or changed.

use async_trait::async_trait;
use rmlx_types::options::qbit::check;
use rmlx_types::{DaemonOptions, TaskError};
use serde_json::{Map, Value};

use crate::api::Form;
use crate::{Qbit, failed};

#[async_trait]
impl DaemonOptions for Qbit {
    async fn current(&self) -> Result<Vec<(String, String)>, TaskError> {
        let Some(api) = self.daemon.api().await else { return Ok(Vec::new()) };
        let text = api.get("app/preferences", &[]).await.map_err(failed)?;
        let preferences: Map<String, Value> = serde_json::from_str(&text).map_err(failed)?;
        Ok(preferences
            .into_iter()
            .filter(|(key, _)| key != "listen_port" && !key.starts_with("rss") && check(key).is_ok())
            .map(|(key, value)| match value {
                Value::String(text) => (key, text),
                other => (key, other.to_string()),
            })
            .collect())
    }

    async fn apply(&self, options: &[(String, String)]) -> Result<(), TaskError> {
        let Some(api) = self.daemon.api().await else { return Ok(()) };
        let preferences: Map<String, Value> = options
            .iter()
            .filter(|(key, _)| check(key).is_ok())
            .map(|(key, value)| {
                (key.clone(), serde_json::from_str(value).unwrap_or_else(|_| Value::String(value.clone())))
            })
            .collect();
        if preferences.is_empty() {
            return Ok(());
        }
        let json = Value::Object(preferences).to_string();
        api.post("app/setPreferences", &Form::of(&[("json", &json)])).await.map_err(failed)?;
        Ok(())
    }
}
