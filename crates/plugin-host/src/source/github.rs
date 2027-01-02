//! Fetches a plugin from a GitHub release through the API. `Release`, `Asset`: the release and its files; `release`:
//! finds it, not using `releases/latest`; `sum`: a file's line in `SHA256SUMS`; `json`: decodes a response.

use std::fs;
use std::path::Path;

use rmlx_plugin_api::manifest::Manifest;
use serde::Deserialize;

use super::Sources;
use crate::lifecycle::Error;

const JSON: &str = "application/vnd.github+json";
const BYTES: &str = "application/octet-stream";
const TOML: &str = ".plugin.toml";
const SUMS: &str = "SHA256SUMS";

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    url: String,
}

impl Release {
    fn plugins(&self) -> Vec<&str> {
        self.assets.iter().filter_map(|asset| asset.name.strip_suffix(TOML)).collect()
    }

    fn asset(&self, name: &str) -> Result<&Asset, Error> {
        let missing = || Error::Refused(format!("release {} has no {name}", self.tag_name));
        self.assets.iter().find(|asset| asset.name == name).ok_or_else(missing)
    }
}

impl Sources {
    pub(super) async fn release(
        &self,
        repo: &str,
        tag: Option<&str>,
        pick: Option<&str>,
        stage: &Path,
    ) -> Result<Manifest, Error> {
        let api = self.api.as_str().trim_end_matches('/');
        let release = match tag {
            Some(tag) => json::<Release>(&self.get(&format!("{api}/repos/{repo}/releases/tags/{tag}"), JSON).await?)?,
            None => json::<Vec<Release>>(&self.get(&format!("{api}/repos/{repo}/releases?per_page=50"), JSON).await?)?
                .into_iter()
                .find(|r| !r.draft && !r.prerelease && pick.is_none_or(|pick| r.plugins().contains(&pick)))
                .ok_or_else(|| Error::Refused(format!("{repo} has no release of {}", pick.unwrap_or("a plugin"))))?,
        };
        let names = release.plugins();
        let name = match (pick, names.as_slice()) {
            (Some(pick), _) if names.contains(&pick) => pick,
            (Some(pick), _) => return Err(Error::Refused(format!("{pick} is not in {repo}@{}", release.tag_name))),
            (None, [one]) => one,
            (None, []) => return Err(Error::Refused(format!("{repo}@{} holds no plugin", release.tag_name))),
            (None, _) => return Err(Error::Choose(names.iter().map(|&n| n.to_owned()).collect())),
        };
        let sums = String::from_utf8_lossy(&self.get(&release.asset(SUMS)?.url, BYTES).await?).into_owned();
        let folder = stage.join("plugin");
        fs::create_dir(&folder)?;
        for (asset, file) in [(format!("{name}{TOML}"), "plugin.toml"), (format!("{name}.wasm"), "plugin.wasm")] {
            let bytes = self.get(&release.asset(&asset)?.url, BYTES).await?;
            let expected = sum(&sums, &asset).ok_or_else(|| Error::Refused(format!("{SUMS} doesn't list {asset}")))?;
            super::checksum(&bytes, expected)?;
            fs::write(folder.join(file), bytes)?;
        }
        let manifest = Manifest::parse(&fs::read_to_string(folder.join("plugin.toml"))?)
            .map_err(|e| Error::Refused(format!("{name}{TOML}: {e}")))?;
        if manifest.name != name {
            return Err(Error::Refused(format!("{name}{TOML} names the plugin {}", manifest.name)));
        }
        Ok(manifest)
    }
}

fn sum<'a>(sums: &'a str, file: &str) -> Option<&'a str> {
    sums.lines().find_map(|line| {
        let (hex, name) = line.trim().split_once(char::is_whitespace)?;
        (name.trim_start().trim_start_matches('*') == file).then_some(hex)
    })
}

fn json<T: for<'de> Deserialize<'de>>(bytes: &[u8]) -> Result<T, Error> {
    serde_json::from_slice(bytes).map_err(|e| Error::Failed(format!("GitHub's answer is unreadable: {e}")))
}
