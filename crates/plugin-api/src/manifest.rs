// Parsing and checking `plugin.toml`. `Manifest`: `parse`, `to_toml`, `validate`, and `check` against this bot's
// versions; `Api`: the SDK version and which ones the host accepts; `ManifestError`: names the bad field;
// `valid_name`: the plugin name rule.

//! Reads and checks `plugin.toml`. **For the bot and the test kit**; a plugin's own code doesn't need it. Needs the
//! `manifest` feature.
//!
//! Plugin authors want the [guide's page][page] about `plugin.toml`.
//!
//! [page]: https://docs.rs/rmlx-plugin-api/latest/rmlx_plugin_api/guide/manifest/
//!
//! ```rust
//! use rmlx_plugin_api::manifest::{API, Manifest, Permission};
//!
//! let manifest = Manifest::parse(
//!     r#"
//!     name = "hello"
//!     version = "0.1.0"
//!     kind = "search"
//!     api = "0.3"
//!     permissions = ["net:*.example.com"]
//!     "#,
//! )?;
//! assert!(API.accepts(manifest.api));
//! assert!(manifest.permissions[0].allows_host("api.example.com"));
//! assert!("net:https://example.com".parse::<Permission>().is_err());
//! # Ok::<(), rmlx_plugin_api::manifest::ManifestError>(())
//! ```

mod command;
mod permission;
mod schema;
#[cfg(test)]
mod tests;

use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;

pub use command::{Access, Attachment, Command};
pub use permission::Permission;
pub use schema::{Kind as SettingKind, Setting, Value};
use semver::Version;
use serde::{Deserialize, Serialize};

/// The interface version of this crate, which the bot compares with the `api` in `plugin.toml`.
pub const API: Api = Api { major: 0, minor: 3 };

/// A whole `plugin.toml`. An unknown field is an error.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    /// The plugin's name: a letter, then 1 to 31 of `a-z`, `0-9` and `_`.
    pub name: String,
    /// Its version, `major.minor.patch`.
    pub version: Version,
    /// What it does.
    pub kind: PluginKind,
    /// The interface version it was built for.
    pub api: Api,
    /// One line about it, which the owner reads.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// Who made it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub author: String,
    /// The oldest bot version it works with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_bot: Option<Version>,
    /// Where it runs: `*`, the default, or `<os>-<arch>` names.
    #[serde(default = "any_platform")]
    pub platforms: Vec<String>,
    /// Programs that must be installed.
    #[serde(default)]
    pub requires: Vec<String>,
    /// Everything it asks the owner for.
    #[serde(default)]
    pub permissions: Vec<Permission>,
    /// The hosts of the links a resolver takes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub domains: Vec<String>,
    /// A command plugin's commands.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub commands: Vec<Command>,
    /// Its settings, by key.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub config_schema: BTreeMap<String, Setting>,
}

/// The kinds of plugin. Each has a page in the [guide](https://docs.rs/rmlx-plugin-api/latest/rmlx_plugin_api/guide/).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PluginKind {
    /// Adds commands.
    Command,
    /// Turns links into downloads.
    Resolver,
    /// Uploads files to a host.
    Uploader,
    /// Adds a source to `/search`.
    Search,
    /// Unpacks archives.
    Extractor,
    /// Packs archives.
    Compressor,
    /// Downloads a source itself.
    Downloader,
}

/// An interface version, written `major.minor`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Api {
    /// The first number. While it is 0, every `minor` is its own interface.
    pub major: u32,
    /// The second number.
    pub minor: u32,
}

/// What is wrong with a `plugin.toml`.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{field}: {message}")]
pub struct ManifestError {
    /// Where, such as `commands[0]`. `plugin.toml` for a mistake that TOML or a value's type already shows.
    pub field: String,
    /// What.
    pub message: String,
}

fn any_platform() -> Vec<String> {
    vec!["*".into()]
}

fn error(field: impl Into<String>, message: impl Into<String>) -> ManifestError {
    ManifestError { field: field.into(), message: message.into() }
}

pub(crate) fn valid_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && (2..=32).contains(&name.len())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

impl Manifest {
    /// Reads and checks a `plugin.toml`.
    ///
    /// # Errors
    ///
    /// The first mistake found.
    pub fn parse(text: &str) -> Result<Self, ManifestError> {
        let manifest: Self = toml::from_str(text).map_err(|e| error("plugin.toml", e.message()))?;
        manifest.validate()?;
        Ok(manifest)
    }

    /// Writes it back as TOML.
    #[must_use]
    pub fn to_toml(&self) -> String {
        toml::to_string(self).unwrap_or_default()
    }

    fn validate(&self) -> Result<(), ManifestError> {
        if !valid_name(&self.name) {
            return Err(error("name", format!("`{}` must match [a-z][a-z0-9_]{{1,31}}", self.name)));
        }
        for platform in &self.platforms {
            let ok = platform == "*"
                || platform.split_once('-').is_some_and(|(os, arch)| {
                    [os, arch].iter().all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
                });
            if !ok {
                return Err(error("platforms", format!("`{platform}` is not `*` or `<os>-<arch>`")));
            }
        }
        if let Some(tool) = self.requires.iter().find(|t| !permission::valid_tool(t)) {
            return Err(error("requires", format!("`{tool}` is not a tool name")));
        }
        if let Some(glob) = self.domains.iter().find(|glob| !permission::valid_glob(glob)) {
            return Err(error("domains", format!("`{glob}` is not a lowercase host, `*.host` or `*`")));
        }
        if !self.domains.is_empty() && self.kind != PluginKind::Resolver {
            return Err(error("domains", "only a resolver has domains"));
        }
        match (self.kind, self.commands.is_empty()) {
            (PluginKind::Command, true) => return Err(error("commands", "a command plugin needs at least one")),
            (kind, false) if kind != PluginKind::Command => {
                return Err(error("commands", "only a command plugin has commands"));
            }
            _ => {}
        }
        let mut seen = Vec::new();
        for (i, command) in self.commands.iter().enumerate() {
            command.validate(&format!("commands[{i}]"))?;
            for name in command.names() {
                if seen.contains(&name) {
                    return Err(error(format!("commands[{i}]"), format!("`{name}` is used twice")));
                }
                seen.push(name);
            }
        }
        for (key, setting) in &self.config_schema {
            setting.validate(&format!("config_schema.{key}"))?;
        }
        Ok(())
    }

    /// Whether a bot of this version can run the plugin.
    ///
    /// # Errors
    ///
    /// `api` when [`API`] doesn't accept the plugin's version, `min_bot` when the bot is too old.
    pub fn check(&self, bot: &Version) -> Result<(), ManifestError> {
        if !API.accepts(self.api) {
            return Err(error("api", format!("{} is not supported; this bot takes {}", self.api, API.supported())));
        }
        if let Some(min) = self.min_bot.as_ref().filter(|min| *min > bot) {
            return Err(error("min_bot", format!("needs bot v{min} or newer, this is {bot}")));
        }
        Ok(())
    }
}

impl Api {
    /// Whether a host with this version runs a plugin built for `plugin`.
    ///
    /// At major 0 only the very same version. From 1.0 on, an equal or older minor of the same major, and all of the
    /// major before it.
    #[must_use]
    pub fn accepts(self, plugin: Self) -> bool {
        if self.major == 0 {
            return plugin == self;
        }
        plugin.major + 1 == self.major || (plugin.major == self.major && plugin.minor <= self.minor)
    }

    fn supported(self) -> String {
        match self.major {
            0 => self.to_string(),
            1 => format!("{}.0 to {self}", self.major),
            _ => format!("{}.x and {}.0 to {self}", self.major - 1, self.major),
        }
    }
}

impl fmt::Display for Api {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}", self.major, self.minor)
    }
}

impl FromStr for Api {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let parsed = text
            .split_once('.')
            .and_then(|(major, minor)| Some(Self { major: major.parse().ok()?, minor: minor.parse().ok()? }));
        parsed.ok_or_else(|| format!("api `{text}` is not `major.minor`"))
    }
}

impl TryFrom<String> for Api {
    type Error = String;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        text.parse()
    }
}

impl From<Api> for String {
    fn from(api: Api) -> Self {
        api.to_string()
    }
}
