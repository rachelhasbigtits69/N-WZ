//! A test plugin host keeping plugins in memory: `FakePlugins`, with special uploads and marketplace ids that hold two
//! plugins or are refused.

use std::sync::{Mutex, PoisonError};

use async_trait::async_trait;
use rmlx_types::{
    ApprovalCard, IndexEntry, InstallFrom, InstalledPlugin, Marketplace, PermissionAsk, PluginError, PluginSetting,
    PluginState, Plugins,
};

#[derive(Debug, Default)]
pub(super) struct FakePlugins {
    pub installed: Mutex<Vec<InstalledPlugin>>,
    pub market: Vec<IndexEntry>,
}

pub(super) fn plugin(name: &str, state: PluginState) -> InstalledPlugin {
    InstalledPlugin {
        name: name.into(),
        version: "1.0.0".into(),
        kind: "command".into(),
        description: format!("The {name} plugin."),
        author: "rmlx".into(),
        source: format!("SilentDemonSD/rmlx-plugins@{name}-v1.0.0"),
        state,
        commands: vec![name.into()],
    }
}

pub(super) fn entry(id: &str, version: &str, installed: bool) -> IndexEntry {
    IndexEntry {
        id: id.into(),
        name: id.into(),
        version: version.into(),
        author: "rmlx".into(),
        description: format!("The {id} plugin."),
        icon: String::new(),
        tags: vec!["search".into()],
        index: "official".into(),
        installed,
    }
}

impl FakePlugins {
    fn set(&self, name: &str, state: PluginState) -> Result<(), PluginError> {
        let mut installed = self.installed.lock().unwrap_or_else(PoisonError::into_inner);
        let p = installed.iter_mut().find(|p| p.name == name).ok_or(PluginError::Refused(format!("no {name}")))?;
        p.state = state;
        Ok(())
    }
}

fn card(name: &str) -> ApprovalCard {
    let ask = |permission: &str, words: &str, granted| PermissionAsk {
        permission: permission.into(),
        words: words.into(),
        granted,
    };
    ApprovalCard {
        name: name.into(),
        version: "1.0.0".into(),
        description: "Says it back.".into(),
        author: "rmlx".into(),
        asks: vec![
            ask("net:api.example.com", "reach api.example.com", false),
            ask("fs:plugin-data", "keep files in its own data folder", false),
        ],
    }
}

#[async_trait]
impl Plugins for FakePlugins {
    async fn list(&self) -> Vec<InstalledPlugin> {
        self.installed.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    async fn marketplace(&self, _: bool) -> Result<Marketplace, PluginError> {
        Ok(Marketplace { entries: self.market.clone(), problems: Vec::new() })
    }

    async fn install(&self, from: InstallFrom, pick: Option<String>) -> Result<ApprovalCard, PluginError> {
        if from == InstallFrom::Upload(b"two".to_vec()) && pick.is_none() {
            return Err(PluginError::Choose(vec!["a".into(), "b".into()]));
        }
        if let InstallFrom::Market(id) = &from
            && !self.market.iter().any(|e| &e.id == id)
        {
            return Err(PluginError::Refused(format!("{id} is not in the marketplace")));
        }
        let name = pick.unwrap_or_else(|| "echo".into());
        self.installed.lock().unwrap_or_else(PoisonError::into_inner).push(plugin(&name, PluginState::Unapproved));
        Ok(card(&name))
    }

    async fn card(&self, name: &str) -> Result<ApprovalCard, PluginError> {
        Ok(card(name))
    }

    async fn approve(&self, name: &str) -> Result<(), PluginError> {
        self.set(name, PluginState::Disabled)
    }

    async fn enable(&self, name: &str) -> Result<(), PluginError> {
        self.set(name, PluginState::Enabled)
    }

    async fn disable(&self, name: &str) -> Result<(), PluginError> {
        self.set(name, PluginState::Disabled)
    }

    async fn update(&self, name: &str) -> Result<ApprovalCard, PluginError> {
        Ok(card(name))
    }

    async fn uninstall(&self, name: &str) -> Result<(), PluginError> {
        self.installed.lock().unwrap_or_else(PoisonError::into_inner).retain(|p| p.name != name);
        Ok(())
    }

    async fn settings(&self, _: &str) -> Result<Vec<PluginSetting>, PluginError> {
        Ok(vec![PluginSetting {
            key: "api_key".into(),
            kind: "str".into(),
            description: "The site's key.".into(),
            value: Some("***abcd".into()),
            default: None,
            secret: true,
            min: None,
            max: None,
            choices: Vec::new(),
        }])
    }

    async fn set_setting(&self, _: &str, _: &str, _: Option<String>) -> Result<(), PluginError> {
        Ok(())
    }
}
