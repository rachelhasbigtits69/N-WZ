//! `/plugins` through the door: Sudo lists, browses and installs; only the owner approves, toggles, updates,
//! uninstalls and configures. `with_plugins`: attaches the host; `changed`: audits each change; `plugins_*`: one per
//! operation. Installs stay disabled until approved.

use std::sync::Arc;

use rmlx_types::{
    Actor, ApprovalCard, ChatRef, InstallFrom, InstalledPlugin, Marketplace, PluginError, PluginSetting, Plugins,
};

use super::{Core, CoreError};
use crate::access::gates::Refusal;

fn refused(error: PluginError) -> CoreError {
    match error {
        PluginError::Choose(names) => CoreError::PluginChoose(names),
        error => CoreError::Refused(Refusal::new("core.plugin", &[("error", error.to_string())])),
    }
}

impl Core {
    #[must_use]
    pub fn with_plugins(mut self, plugins: Arc<dyn Plugins>) -> Self {
        self.plugins = Some(plugins);
        self
    }

    async fn seam(&self, actor: &Actor, chat: Option<ChatRef>, admin: bool) -> Result<&dyn Plugins, CoreError> {
        let op = if admin { &self.ops.plugin_admin } else { &self.ops.plugins };
        self.check(actor, op, None, chat).await?;
        self.plugins.as_deref().ok_or(CoreError::NoPlugins)
    }

    async fn changed<T>(
        &self,
        actor: &Actor,
        action: &str,
        name: &str,
        done: Result<T, PluginError>,
    ) -> Result<T, CoreError> {
        let result = if done.is_ok() { "ok" } else { "failed" };
        self.audit.record(actor, action, name, result).await;
        done.map_err(refused)
    }

    pub async fn plugins_list(&self, actor: &Actor, chat: Option<ChatRef>) -> Result<Vec<InstalledPlugin>, CoreError> {
        Ok(self.seam(actor, chat, false).await?.list().await)
    }

    pub async fn plugins_marketplace(
        &self,
        actor: &Actor,
        chat: Option<ChatRef>,
        refresh: bool,
    ) -> Result<Marketplace, CoreError> {
        self.seam(actor, chat, false).await?.marketplace(refresh).await.map_err(refused)
    }

    pub async fn plugins_install(
        &self,
        actor: &Actor,
        chat: Option<ChatRef>,
        from: InstallFrom,
        pick: Option<String>,
    ) -> Result<ApprovalCard, CoreError> {
        let seam = self.seam(actor, chat, false).await?;
        let source = match &from {
            InstallFrom::Github(repo) => repo.clone(),
            InstallFrom::Url(url) => url.clone(),
            InstallFrom::Upload(_) => "upload".to_owned(),
            InstallFrom::Market(id) => id.clone(),
        };
        let done = seam.install(from, pick).await;
        let target = done.as_ref().map_or_else(|_| source.clone(), |card| format!("{} ({source})", card.name));
        self.changed(actor, "plugin_install", &target, done).await
    }

    pub async fn plugins_card(
        &self,
        actor: &Actor,
        chat: Option<ChatRef>,
        name: &str,
    ) -> Result<ApprovalCard, CoreError> {
        self.seam(actor, chat, true).await?.card(name).await.map_err(refused)
    }

    pub async fn plugins_approve(&self, actor: &Actor, chat: Option<ChatRef>, name: &str) -> Result<(), CoreError> {
        let done = self.seam(actor, chat, true).await?.approve(name).await;
        self.changed(actor, "plugin_approve", name, done).await
    }

    pub async fn plugins_enable(&self, actor: &Actor, chat: Option<ChatRef>, name: &str) -> Result<(), CoreError> {
        let done = self.seam(actor, chat, true).await?.enable(name).await;
        self.changed(actor, "plugin_enable", name, done).await
    }

    pub async fn plugins_disable(&self, actor: &Actor, chat: Option<ChatRef>, name: &str) -> Result<(), CoreError> {
        let done = self.seam(actor, chat, true).await?.disable(name).await;
        self.changed(actor, "plugin_disable", name, done).await
    }

    pub async fn plugins_update(
        &self,
        actor: &Actor,
        chat: Option<ChatRef>,
        name: &str,
    ) -> Result<ApprovalCard, CoreError> {
        let done = self.seam(actor, chat, true).await?.update(name).await;
        self.changed(actor, "plugin_update", name, done).await
    }

    pub async fn plugins_uninstall(&self, actor: &Actor, chat: Option<ChatRef>, name: &str) -> Result<(), CoreError> {
        let done = self.seam(actor, chat, true).await?.uninstall(name).await;
        self.changed(actor, "plugin_uninstall", name, done).await
    }

    pub async fn plugins_settings(
        &self,
        actor: &Actor,
        chat: Option<ChatRef>,
        name: &str,
    ) -> Result<Vec<PluginSetting>, CoreError> {
        self.seam(actor, chat, true).await?.settings(name).await.map_err(refused)
    }

    pub async fn plugins_set_setting(
        &self,
        actor: &Actor,
        chat: Option<ChatRef>,
        name: &str,
        key: &str,
        value: Option<String>,
    ) -> Result<(), CoreError> {
        let done = self.seam(actor, chat, true).await?.set_setting(name, key, value).await;
        self.changed(actor, "plugin_setting", &format!("{name}.{key}"), done).await
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use async_trait::async_trait;
    use rmlx_store::AuditEntry;
    use rmlx_types::{
        ApprovalCard, InstallFrom, InstalledPlugin, Marketplace, PluginError, PluginSetting, Plugins, UserId,
    };

    use crate::core::tests::{OWNER, SUDO, actor, setup};

    #[derive(Debug)]
    struct Fixture;

    #[async_trait]
    impl Plugins for Fixture {
        async fn list(&self) -> Vec<InstalledPlugin> {
            Vec::new()
        }
        async fn marketplace(&self, _: bool) -> Result<Marketplace, PluginError> {
            Ok(Marketplace::default())
        }
        async fn install(&self, _: InstallFrom, _: Option<String>) -> Result<ApprovalCard, PluginError> {
            self.card("fixture").await
        }
        async fn card(&self, name: &str) -> Result<ApprovalCard, PluginError> {
            let (version, description, author) = ("1.0.0".into(), String::new(), "rmlx".into());
            Ok(ApprovalCard { name: name.into(), version, description, author, asks: Vec::new() })
        }
        async fn approve(&self, _: &str) -> Result<(), PluginError> {
            Ok(())
        }
        async fn enable(&self, _: &str) -> Result<(), PluginError> {
            Ok(())
        }
        async fn disable(&self, _: &str) -> Result<(), PluginError> {
            Ok(())
        }
        async fn update(&self, _: &str) -> Result<ApprovalCard, PluginError> {
            Err(PluginError::Failed("no update".into()))
        }
        async fn uninstall(&self, _: &str) -> Result<(), PluginError> {
            Ok(())
        }
        async fn settings(&self, _: &str) -> Result<Vec<PluginSetting>, PluginError> {
            Ok(Vec::new())
        }
        async fn set_setting(&self, _: &str, _: &str, _: Option<String>) -> Result<(), PluginError> {
            Ok(())
        }
    }

    #[tokio::test]
    async fn installing_and_enabling_a_plugin_records_who_did_each() {
        let s = setup().await;
        let core = s.core.with_plugins(Arc::new(Fixture));
        let from = InstallFrom::Github("someone/fixture".into());
        core.plugins_install(&actor(SUDO), None, from, None).await.unwrap();
        core.plugins_enable(&actor(OWNER), None, "fixture").await.unwrap();

        let mut log = s.store.load_all::<AuditEntry>().await.unwrap();
        log.sort_by_key(|e| (e.time, e.seq));
        let shown: Vec<(UserId, &str, &str, &str)> =
            log.iter().map(|e| (e.actor, e.action.as_str(), e.target.as_str(), e.result.as_str())).collect();
        let expected =
            [(SUDO, "plugin_install", "fixture (someone/fixture)", "ok"), (OWNER, "plugin_enable", "fixture", "ok")];
        assert_eq!(shown, expected);
    }
}
