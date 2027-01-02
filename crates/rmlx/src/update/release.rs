//! The signed `SHA256SUMS`, whose trusted comment names the release. `verify`: checks the signature before reading
//! anything; `sha256`: an archive's sum; `asset`: an archive's name; `pick`: the one for this build and its sum, the
//! full one when a build without MEGA finds no light one.

use minisign_verify::{PublicKey, Signature};
use rmlx_types::UpdateError;
use semver::Version;

#[derive(Debug)]
pub(super) struct Release {
    pub(super) version: Version,
    sums: String,
}

pub(super) fn verify(key: &str, sums: &[u8], signature: &[u8]) -> Result<Release, UpdateError> {
    let key = PublicKey::from_base64(key).map_err(|_| UpdateError::Signature)?;
    let signature = std::str::from_utf8(signature).ok().and_then(|s| Signature::decode(s).ok());
    let signature = signature.ok_or(UpdateError::Signature)?;
    key.verify(sums, &signature, false).map_err(|_| UpdateError::Signature)?;
    let version = signature.trusted_comment().strip_prefix("rmlx ").and_then(|v| Version::parse(v.trim()).ok());
    let sums = String::from_utf8(sums.to_vec()).ok();
    match (version, sums) {
        (Some(version), Some(sums)) => Ok(Release { version, sums }),
        _ => Err(UpdateError::Signature),
    }
}

impl Release {
    pub(super) fn sha256(&self, name: &str) -> Option<String> {
        self.sums.lines().find_map(|line| {
            let (hash, file) = line.split_once(char::is_whitespace)?;
            (file.trim_start().trim_start_matches('*') == name).then(|| hash.to_ascii_lowercase())
        })
    }

    pub(super) fn pick(&self, target: &str, mega: bool) -> Option<(String, String)> {
        [mega, true].into_iter().find_map(|mega| {
            let name = asset(&self.version.to_string(), target, mega);
            self.sha256(&name).map(|sum| (name, sum))
        })
    }
}

pub(super) fn asset(version: &str, target: &str, mega: bool) -> String {
    let nomega = if !mega && !target.contains("apple") { "-nomega" } else { "" };
    let ext = if target.contains("windows") { "zip" } else { "tar.gz" };
    format!("rmlx-{version}-{target}{nomega}.{ext}")
}
