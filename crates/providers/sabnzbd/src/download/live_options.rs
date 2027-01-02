//! SABnzbd's live options for the `/bsetting` editor, hiding key, password and folders. `current`, `apply` (dropped
//! keys reset to defaults), `sync`: pushes servers and options into the running daemon.

use std::sync::{Mutex, MutexGuard, PoisonError};

use async_trait::async_trait;
use rmlx_types::options::sabnzbd::check;
use rmlx_types::{DaemonOptions, TaskError};

use super::Sab;
use super::daemon::{self, failed};
use crate::download::ini;

fn lock(applied: &Mutex<Vec<String>>) -> MutexGuard<'_, Vec<String>> {
    applied.lock().unwrap_or_else(PoisonError::into_inner)
}

fn name(server: &ini::Server) -> String {
    server.fields().iter().find(|(key, _)| key == "name").map_or(String::new(), |(_, value)| value.clone())
}

#[async_trait]
impl DaemonOptions for Sab {
    async fn current(&self) -> Result<Vec<(String, String)>, TaskError> {
        let Some(api) = self.daemon.api().await else { return Ok(Vec::new()) };
        let mut misc = api.misc().await.map_err(failed)?;
        misc.retain(|(key, _)| check(key).is_ok());
        misc.sort();
        Ok(misc)
    }

    async fn apply(&self, options: &[(String, String)]) -> Result<(), TaskError> {
        let Some(api) = self.daemon.api().await else { return Ok(()) };
        let mut keys = Vec::new();
        for (key, value) in options {
            if check(key).is_err() {
                continue;
            }
            api.set_misc(key, value).await.map_err(failed)?;
            keys.push(key.clone());
        }
        let dropped: Vec<String> = lock(&self.applied).iter().filter(|key| !keys.contains(key)).cloned().collect();
        if !dropped.is_empty() {
            api.reset_misc(&dropped).await.map_err(failed)?;
        }
        *lock(&self.applied) = keys;
        Ok(())
    }

    async fn sync(&self) -> Result<(), TaskError> {
        let servers = ini::servers(&daemon::usenet(&*self.daemon.settings))?;
        let Some(api) = self.daemon.api().await else { return Ok(()) };
        let wanted: Vec<String> = servers.iter().map(name).collect();
        for server in &servers {
            api.set_server(server.fields()).await.map_err(failed)?;
        }
        for have in api.servers().await.map_err(failed)? {
            if !wanted.contains(&have) {
                api.delete_server(&have).await.map_err(failed)?;
            }
        }
        self.apply(&daemon::options(&*self.daemon.settings)).await
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::Mutex;
    use std::time::Duration;

    use rmlx_types::{DaemonOptions, OptionValue, Secret, Settings, TaskError};
    use serde_json::json;

    use super::Sab;
    use crate::download::daemon::Daemon;
    use crate::download::testing::{Fake, KEY};

    const SERVERS: &str = r#"[
        {"name": "main", "host": "news.example.com", "username": "u", "password": "p"},
        {"name": "backup", "host": "backup.example.com", "username": "u2", "password": "p2"}
    ]"#;

    struct Cfg(Option<&'static str>, Vec<&'static str>);

    impl Settings for Cfg {
        fn get(&self, key: &str) -> Option<OptionValue> {
            match key {
                "USENET_SERVERS" => self.0.map(|text| OptionValue::Str(text.to_owned())),
                "SABNZBD_OPTIONS" => {
                    Some(OptionValue::List(self.1.iter().map(|text| OptionValue::Str((*text).to_owned())).collect()))
                }
                _ => None,
            }
        }
    }

    fn sab(fake: &Fake, servers: Option<&'static str>, options: &[&'static str]) -> Sab {
        Sab {
            daemon: Daemon::fixed(fake.port, Secret::new(KEY), Arc::new(Cfg(servers, options.to_vec()))),
            allow_private_urls: false,
            delay: Duration::from_millis(1),
            applied: Mutex::default(),
        }
    }

    #[tokio::test]
    async fn current_lists_only_allowed_keys_and_only_once_connected() {
        let fake = Fake::start();
        let sab = sab(&fake, Some(SERVERS), &[]);
        assert_eq!(DaemonOptions::current(&sab).await.unwrap(), Vec::new());
        sab.daemon.connect().await.unwrap();
        assert_eq!(DaemonOptions::current(&sab).await.unwrap(), vec![("bandwidth_max".to_owned(), "125M".to_owned())]);
    }

    #[tokio::test]
    async fn apply_sets_only_allowed_keys_and_a_later_empty_apply_resets_the_dropped_one() {
        let fake = Fake::start();
        let sab = sab(&fake, Some(SERVERS), &[]);
        sab.daemon.connect().await.unwrap();
        sab.apply(&[("bandwidth_max".to_owned(), "50M".to_owned()), ("api_key".to_owned(), "evil".to_owned())])
            .await
            .unwrap();
        let sets: Vec<String> = fake
            .requests()
            .iter()
            .filter(|seen| seen.form.contains("mode=set_config&section=misc"))
            .map(|seen| seen.form.clone())
            .collect();
        assert_eq!(
            sets,
            vec![format!("apikey={KEY}&output=json&mode=set_config&section=misc&keyword=bandwidth_max&value=50M")]
        );
        assert!(!fake.requests().iter().any(|seen| seen.form.contains("evil")));

        sab.apply(&[]).await.unwrap();
        assert_eq!(
            fake.called("mode=set_config_default").await,
            format!("apikey={KEY}&output=json&mode=set_config_default&keyword=bandwidth_max")
        );
    }

    #[tokio::test]
    async fn sync_pushes_the_wanted_servers_deletes_a_stale_one_and_refuses_without_servers() {
        let fake = Fake::start();
        let sync_sab = sab(&fake, Some(SERVERS), &["bandwidth_max=50M"]);
        sync_sab.daemon.connect().await.unwrap();
        fake.state.lock().unwrap().servers = vec![json!({"name": "stale"})];
        sync_sab.sync().await.unwrap();
        let names: Vec<String> = fake
            .state
            .lock()
            .unwrap()
            .servers
            .iter()
            .map(|server| server["name"].as_str().unwrap_or_default().to_owned())
            .collect();
        assert_eq!(names, vec!["main".to_owned(), "backup".to_owned()]);

        let before = fake.requests().len();
        let empty = sab(&fake, None, &[]);
        assert!(
            matches!(DaemonOptions::sync(&empty).await, Err(TaskError::Failed { key, .. }) if key == "tg_nzb.no_servers")
        );
        assert_eq!(fake.requests().len(), before);
    }
}
