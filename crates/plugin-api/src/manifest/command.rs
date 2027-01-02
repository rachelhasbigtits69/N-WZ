//! A plugin's declared commands. `Command`: name, aliases and `validate`; `Access`: who may run it; `Attachment`: the
//! replied file it reads; `valid_command`: Telegram's naming rule.

use serde::{Deserialize, Serialize};

use super::{ManifestError, error};

/// One `[[commands]]` table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Command {
    /// The command, without `/`: 1 to 32 of `a-z`, `0-9` and `_`.
    pub name: String,
    /// More words for it.
    #[serde(default)]
    pub aliases: Vec<String>,
    /// Who may run it.
    #[serde(default)]
    pub access: Access,
    /// What it does, in one line.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// How to use it, such as `/weather <city>`. A second word means that it needs input.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub usage: String,
    /// A text to show until the reply is there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending: Option<String>,
    /// Asks for the file in the message the user replied to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attachment: Option<Attachment>,
}

/// Who may run a command.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Access {
    /// Everyone who may use the bot. The default.
    #[default]
    Authorized,
    /// The owner and sudo users.
    Sudo,
    /// Only the owner.
    Owner,
}

/// How much of a replied file the plugin gets, in bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Attachment {
    /// A file up to this size comes whole.
    pub whole_up_to: u64,
    /// Of a larger file only this much comes, from its start. From 1 to `whole_up_to`.
    pub head: u64,
}

fn valid_command(name: &str) -> bool {
    (1..=32).contains(&name.len()) && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

impl Command {
    /// The name and all aliases.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        std::iter::once(self.name.as_str()).chain(self.aliases.iter().map(String::as_str))
    }

    pub(super) fn validate(&self, field: &str) -> Result<(), ManifestError> {
        if let Some(bad) = self.names().find(|name| !valid_command(name)) {
            return Err(error(field, format!("`{bad}` must be 1 to 32 of a-z, 0-9 and _")));
        }
        if self.attachment.is_some_and(|a| a.head == 0 || a.head > a.whole_up_to) {
            return Err(error(format!("{field}.attachment"), "`head` must be between 1 and `whole_up_to`"));
        }
        Ok(())
    }
}
