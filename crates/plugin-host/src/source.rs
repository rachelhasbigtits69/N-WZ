//! Where plugins come from: GitHub release, URL or uploaded archive, plus marketplace indexes. `Source::parse`: reads
//! a spec; `record`: what is stored for refetching; `Sources::fetch`: downloads into staging, sending the GitHub token
//! only to the API host; `checksum`, `sha256`: verification.

mod archive;
mod github;
mod index;
mod url;

use std::fmt;
use std::path::Path;
use std::sync::Mutex;
use std::time::Instant;

pub use archive::unpack;
pub use index::{Entry, Market};
use rmlx_net::{Client, Url};
use rmlx_plugin_api::manifest::Manifest;
use rmlx_types::Secret;

use crate::lifecycle::Error;

#[derive(Clone, PartialEq, Eq)]
pub enum Source {
    Github { repo: String, tag: Option<String> },
    Url { url: String, sha256: Option<String> },
    Upload(Vec<u8>),
}

const UPLOAD: &str = "upload";

impl Source {
    pub fn parse(spec: &str) -> Result<Self, Error> {
        let spec = spec.trim();
        if spec == UPLOAD {
            return Err(Error::Refused("an uploaded plugin can't be fetched again; send the archive again".into()));
        }
        let repo = ["https://github.com/", "http://github.com/", "github.com/"]
            .iter()
            .find_map(|prefix| spec.strip_prefix(prefix))
            .unwrap_or(spec);
        match Self::github(repo.trim_end_matches('/')) {
            Some(github) => Ok(github),
            None if spec.contains("://") => Ok(Self::Url { url: spec.into(), sha256: None }),
            None => Err(Error::Refused(format!("expected owner/repo, got {spec}"))),
        }
    }

    fn github(spec: &str) -> Option<Self> {
        let (repo, tag) = match spec.rsplit_once('@') {
            Some((repo, tag)) if !tag.is_empty() => (repo, Some(tag.to_owned())),
            _ => (spec, None),
        };
        let repo = repo.strip_suffix(".git").unwrap_or(repo);
        let valid = |part: &str| {
            !matches!(part, "" | "." | "..")
                && part.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '+'))
        };
        let (owner, name) = repo.split_once('/')?;
        let ok = valid(owner) && valid(name) && tag.as_deref().is_none_or(valid);
        ok.then(|| Self::Github { repo: repo.into(), tag })
    }

    #[must_use]
    pub fn record(&self) -> String {
        match self {
            Self::Github { repo, tag: Some(tag) } => format!("{repo}@{tag}"),
            Self::Github { repo, tag: None } => repo.clone(),
            Self::Url { url, .. } => url.clone(),
            Self::Upload(_) => UPLOAD.into(),
        }
    }
}

impl fmt::Debug for Source {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Upload(bytes) => write!(f, "Upload({} bytes)", bytes.len()),
            _ => f.write_str(&self.record()),
        }
    }
}

#[derive(Debug)]
pub struct Sources {
    client: Client,
    api: Url,
    token: Option<Secret>,
    indexes: Vec<String>,
    market: Mutex<Option<(Instant, Market)>>,
}

pub const OFFICIAL: &str = "SilentDemonSD/rmlx-plugins";
pub const GITHUB_API: &str = "https://api.github.com";

impl Sources {
    #[must_use]
    pub fn new(client: Client, api: Url, token: Option<Secret>, indexes: Vec<String>) -> Self {
        Self { client, api, token, indexes, market: Mutex::new(None) }
    }

    pub(crate) async fn fetch(&self, source: &Source, pick: Option<&str>, stage: &Path) -> Result<Manifest, Error> {
        match source {
            Source::Github { repo, tag } => self.release(repo, tag.as_deref(), pick, stage).await,
            Source::Url { url, sha256 } => {
                let bytes = self.get(url, "*/*").await?;
                if let Some(expected) = sha256 {
                    checksum(&bytes, expected)?;
                }
                archive::plugin(bytes, pick, stage).await
            }
            Source::Upload(bytes) => archive::plugin(bytes.clone(), pick, stage).await,
        }
    }
}

fn checksum(bytes: &[u8], expected: &str) -> Result<(), Error> {
    let got = sha256(bytes);
    if got.eq_ignore_ascii_case(expected.trim()) {
        Ok(())
    } else {
        Err(Error::Refused(format!("checksum mismatch: expected {expected}, got {got}")))
    }
}

pub(crate) fn sha256(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(bytes))
}
