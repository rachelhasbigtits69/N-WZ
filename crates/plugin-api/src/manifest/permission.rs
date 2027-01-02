//! The permissions a plugin asks for and the owner approves. `Permission`: network hosts, tools, file areas and AI,
//! parsed and printed as text; `allows_host`: whether a network grant covers a host; `valid_tool`, `valid_glob`: name
//! checks.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

/// One entry of `permissions`. It is parsed from text and printed back as the same text.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub enum Permission {
    /// `net:<host>`: requests to `example.com`, to `*.example.com` or to `*`.
    Net(String),
    /// `run:<tool>`: running that program.
    Run(String),
    /// `fs:task`: the files of the task.
    FsTask,
    /// `fs:plugin-data`: the plugin's own folder.
    FsPluginData,
    /// `ai`: the bot's AI.
    Ai,
}

pub(crate) fn valid_tool(tool: &str) -> bool {
    !tool.is_empty() && tool.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

pub(crate) fn valid_glob(glob: &str) -> bool {
    let host = glob.strip_prefix("*.").unwrap_or(glob);
    glob == "*"
        || (!host.is_empty()
            && host.split('.').all(|label| {
                !label.is_empty()
                    && !label.starts_with('-')
                    && !label.ends_with('-')
                    && label.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
            }))
}

impl Permission {
    /// Whether this is a `net:` permission that covers `host`. `*.example.com` covers the subdomains, not `example.com`
    /// itself.
    #[must_use]
    pub fn allows_host(&self, host: &str) -> bool {
        let Self::Net(glob) = self else { return false };
        let host = host.trim_end_matches('.').to_ascii_lowercase();
        match glob.strip_prefix('*') {
            Some("") => true,
            Some(suffix) => host.len() > suffix.len() && host.ends_with(suffix),
            None => host == *glob,
        }
    }
}

impl FromStr for Permission {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        match text.split_once(':') {
            Some(("net", glob)) if valid_glob(glob) => Ok(Self::Net(glob.into())),
            Some(("net", glob)) => Err(format!("`{glob}` is not a lowercase host, `*.host` or `*`")),
            Some(("run", tool)) if valid_tool(tool) => Ok(Self::Run(tool.into())),
            Some(("fs", "task")) => Ok(Self::FsTask),
            Some(("fs", "plugin-data")) => Ok(Self::FsPluginData),
            None if text == "ai" => Ok(Self::Ai),
            _ => Err(format!("unknown permission `{text}`")),
        }
    }
}

impl fmt::Display for Permission {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Net(glob) => write!(f, "net:{glob}"),
            Self::Run(tool) => write!(f, "run:{tool}"),
            Self::FsTask => f.write_str("fs:task"),
            Self::FsPluginData => f.write_str("fs:plugin-data"),
            Self::Ai => f.write_str("ai"),
        }
    }
}

impl TryFrom<String> for Permission {
    type Error = String;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        text.parse()
    }
}

impl From<Permission> for String {
    fn from(permission: Permission) -> Self {
        permission.to_string()
    }
}
