//! Installs a plugin: fetch, check, compile in staging, move into place and record it disabled until approved.
//! `install`: leaves nothing behind when refused; `check`: api, bot version, platform, requirements and command
//! clashes; `card`, `words`: the permission approval card.

use std::collections::BTreeMap;
use std::fs;

use rmlx_plugin_api::manifest::{Command, Manifest, Permission};
use rmlx_store::Plugin as Record;
use rmlx_types::{ApprovalCard, PermissionAsk};

use super::{Error, Lifecycle, read_manifest, sha256_of};
use crate::source::Source;

pub(super) fn card(manifest: &Manifest, granted: &[Permission]) -> ApprovalCard {
    let asks = manifest.permissions.iter().map(|p| PermissionAsk {
        permission: p.to_string(),
        words: words(p),
        granted: granted.contains(p),
    });
    ApprovalCard {
        name: manifest.name.clone(),
        version: manifest.version.to_string(),
        description: manifest.description.clone(),
        author: manifest.author.clone(),
        asks: asks.collect(),
    }
}

fn words(permission: &Permission) -> String {
    match permission {
        Permission::Net(glob) if glob == "*" => "reach any public site".into(),
        Permission::Net(glob) => match glob.strip_prefix("*.") {
            Some(domain) => format!("reach any site under {domain}"),
            None => format!("reach {glob}"),
        },
        Permission::Run(tool) if cfg!(target_os = "linux") => {
            format!("run the {tool} tool, which can reach any address, local services included")
        }
        Permission::Run(tool) => {
            format!("run the {tool} tool, which can read and change the bot's files and reach any address")
        }
        Permission::FsTask => "read and write the task's files".into(),
        Permission::FsPluginData => "keep files in its own data folder".into(),
        Permission::Ai => "use the AI provider".into(),
    }
}

impl Lifecycle {
    pub async fn install(&self, source: &Source, pick: Option<&str>) -> Result<ApprovalCard, Error> {
        let stage = self.stage()?;
        let manifest = self.sources.fetch(source, pick, stage.path()).await?;
        if self.store.load::<Record>(&manifest.name).await?.is_some() {
            return Err(Error::Refused(format!("{} is already installed", manifest.name)));
        }
        self.check(&manifest).await?;
        let staged = stage.path().join("plugin");
        self.compile(&staged, &manifest).await?;
        let record = Record {
            name: manifest.name.clone(),
            source: source.record(),
            version: manifest.version.to_string(),
            sha256: sha256_of(&staged)?,
            enabled: false,
            permissions: Vec::new(),
            settings: BTreeMap::new(),
        };
        let folder = self.folder(&manifest.name);
        let _ = fs::remove_dir_all(&folder);
        fs::rename(&staged, &folder)?;
        if let Err(e) = self.store.save(&record).await {
            let _ = fs::remove_dir_all(&folder);
            return Err(e.into());
        }
        Ok(card(&manifest, &[]))
    }

    pub(super) async fn check(&self, manifest: &Manifest) -> Result<(), Error> {
        manifest.check(&self.bot).map_err(|e| Error::Refused(e.to_string()))?;
        let here = platform();
        if !manifest.platforms.iter().any(|p| p == "*" || here.contains(p)) {
            let wanted = manifest.platforms.join(", ");
            return Err(Error::Refused(format!("platforms: {} runs on {wanted}, this is {}", manifest.name, here[0])));
        }
        if let Some(tool) = manifest.requires.iter().find(|tool| self.tools.find(tool).is_none()) {
            return Err(Error::Refused(format!("requires: {tool} is not installed on this machine")));
        }
        let mut taken: Vec<(String, String)> = self.reserved.iter().map(|c| (c.clone(), "the bot".into())).collect();
        for other in self.store.load_all::<Record>().await? {
            if other.name != manifest.name
                && let Ok(theirs) = read_manifest(&self.folder(&other.name))
            {
                taken.extend(names(&theirs).map(|command| (command.to_owned(), other.name.clone())));
            }
        }
        for command in names(manifest) {
            if let Some((_, owner)) = taken.iter().find(|(name, _)| name == command) {
                return Err(Error::Refused(format!("/{command} is already used by {owner}")));
            }
        }
        Ok(())
    }
}

fn names(manifest: &Manifest) -> impl Iterator<Item = &str> {
    manifest.commands.iter().flat_map(Command::names)
}

fn platform() -> [String; 2] {
    let (os, arch) = (std::env::consts::OS, std::env::consts::ARCH);
    let docker = match arch {
        "x86_64" => "amd64",
        "aarch64" => "arm64",
        other => other,
    };
    [format!("{os}-{arch}"), format!("{os}-{docker}")]
}
