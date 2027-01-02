//! The owner's approved permissions turned into checks that every host function uses. `Grants::new`: refuses a
//! permission the manifest doesn't ask for; `net`, `run`, `ai`, `folder`: what is allowed.

use rmlx_net::HostGlob;
use rmlx_plugin_api::host::fs::Folder;
use rmlx_plugin_api::manifest::{Manifest, Permission};

#[derive(Debug, Clone, Default)]
pub struct Grants {
    net: Vec<HostGlob>,
    tools: Vec<String>,
    task: bool,
    plugin_data: bool,
    ai: bool,
}

impl Grants {
    pub fn new(manifest: &Manifest, approved: &[Permission]) -> Result<Self, Permission> {
        let mut grants = Self::default();
        for permission in approved {
            let refused = || permission.clone();
            if !manifest.permissions.contains(permission) {
                return Err(refused());
            }
            match permission {
                Permission::Net(glob) => grants.net.push(glob.parse().map_err(|_| refused())?),
                Permission::Run(tool) => grants.tools.push(tool.clone()),
                Permission::FsTask => grants.task = true,
                Permission::FsPluginData => grants.plugin_data = true,
                Permission::Ai => grants.ai = true,
            }
        }
        Ok(grants)
    }

    #[must_use]
    pub fn net(&self) -> &[HostGlob] {
        &self.net
    }

    #[must_use]
    pub fn run(&self, tool: &str) -> bool {
        self.tools.iter().any(|granted| granted == tool)
    }

    #[must_use]
    pub fn ai(&self) -> bool {
        self.ai
    }

    #[must_use]
    pub fn folder(&self, folder: Folder) -> bool {
        match folder {
            Folder::Task => self.task,
            Folder::PluginData => self.plugin_data,
        }
    }
}
