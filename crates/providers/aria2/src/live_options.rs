//! aria2's live options for the settings editor. `current`: reads them; `apply`: sends only changed keys to each
//! download then globally; refused names never reach the daemon.

use async_trait::async_trait;
use rmlx_types::options::aria2::check;
use rmlx_types::{DaemonOptions, TaskError};
use serde_json::{Map, Value, json};

use crate::{Aria2, failed};

#[async_trait]
impl DaemonOptions for Aria2 {
    async fn current(&self) -> Result<Vec<(String, String)>, TaskError> {
        let Some(rpc) = self.daemon.rpc().await else { return Ok(Vec::new()) };
        let options = rpc.call("aria2.getGlobalOption", Vec::new()).await.map_err(failed)?;
        Ok(options
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(key, _)| check(key).is_ok())
            .map(|(key, value)| (key.clone(), value.as_str().unwrap_or_default().to_owned()))
            .collect())
    }

    async fn apply(&self, options: &[(String, String)]) -> Result<(), TaskError> {
        let Some(rpc) = self.daemon.rpc().await else { return Ok(()) };
        let now = rpc.call("aria2.getGlobalOption", Vec::new()).await.map_err(failed)?;
        let changed: Map<String, Value> = options
            .iter()
            .filter(|(key, value)| check(key).is_ok() && now.get(key).and_then(Value::as_str) != Some(value.as_str()))
            .map(|(key, value)| (key.clone(), json!(value)))
            .collect();
        if changed.is_empty() {
            return Ok(());
        }
        let keys = json!(["gid", "status"]);
        let lists = rpc
            .multicall(vec![
                ("aria2.tellActive", vec![keys.clone()]),
                ("aria2.tellWaiting", vec![json!(0), json!(1000), keys]),
            ])
            .await
            .map_err(failed)?;
        let gids: Vec<String> = lists
            .into_iter()
            .filter_map(Result::ok)
            .flat_map(|list| list.as_array().cloned().unwrap_or_default())
            .filter(|d| d["status"] != "complete")
            .filter_map(|d| d["gid"].as_str().map(str::to_owned))
            .collect();
        let each = gids.iter().map(|gid| ("aria2.changeOption", vec![json!(gid), Value::Object(changed.clone())]));
        for (gid, done) in gids.iter().zip(rpc.multicall(each.collect()).await.map_err(failed)?) {
            if let Err(error) = done {
                tracing::warn!(gid, %error, "an active download didn't take the new options");
            }
        }
        rpc.call("aria2.changeGlobalOption", vec![Value::Object(changed)]).await.map_err(failed)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use rmlx_types::{DaemonOptions, Secret};
    use serde_json::json;

    use crate::Aria2;
    use crate::testing::{Fake, SECRET};

    #[tokio::test]
    async fn an_edit_reaches_the_daemon_and_each_active_download_and_a_hook_never_does() {
        let fake = Fake::start();
        let aria2 = Aria2::fixed(fake.port, Secret::new(SECRET), Duration::from_secs(60));
        drop(aria2.daemon.connect().await.unwrap());
        fake.set("g7", json!({"status": "active"}));
        fake.set("g8", json!({"status": "paused"}));
        fake.set("g9", json!({"status": "complete"}));
        let options = [("max-download-limit", "1M"), ("on-download-complete", "/bin/sh")];
        let options: Vec<_> = options.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect();
        aria2.apply(&options).await.unwrap();

        let text: String = fake.requests().iter().map(ToString::to_string).collect();
        assert!(text.contains("\"g7\"") && text.contains("\"g8\"") && !text.contains("\"g9\""), "{text}");
        assert!(text.contains("aria2.changeGlobalOption") && text.contains("max-download-limit"), "{text}");
        assert!(!text.contains("on-download-complete"), "{text}");
    }
}
