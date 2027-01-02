//! The `torrents` and `app` calls a task makes. `add`, `info`, `files`, `priority`, `run`, `delete`, `delete_tag`,
//! `nudge`, `version`, covering the stop and pause naming differences between qBittorrent versions.

use serde::Deserialize;

use super::{Api, ApiError, Form, parse};

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub(crate) struct Torrent {
    pub hash: String,
    pub name: String,
    pub state: String,
    pub size: u64,
    pub amount_left: u64,
    pub dlspeed: u64,
    pub upspeed: u64,
    pub uploaded: u64,
    pub ratio: f64,
    pub seeding_time: u64,
    pub num_seeds: u64,
    pub num_leechs: u64,
    pub tags: String,
}

impl Torrent {
    pub(crate) fn tagged(&self, tag: &str) -> bool {
        self.tags.split(',').any(|t| t.trim() == tag)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub(crate) struct File {
    pub name: String,
    pub size: u64,
    pub priority: i64,
}

#[derive(Debug, Default)]
pub(crate) struct Add {
    pub link: Option<String>,
    pub file: Option<Vec<u8>>,
    pub savepath: String,
    pub tag: String,
    pub stopped: bool,
    pub stop_at_metadata: bool,
    pub ratio: Option<f64>,
    pub minutes: Option<u64>,
}

impl Api {
    pub(crate) async fn add(&self, add: Add) -> Result<(), ApiError> {
        let mut form = Form { file: add.file, ..Form::default() };
        if let Some(link) = add.link {
            form.fields.push(("urls", link));
        }
        form.fields.push(("savepath", add.savepath));
        form.fields.push(("tags", add.tag));
        if add.stopped {
            form.fields.push(("stopped", "true".into()));
            form.fields.push(("paused", "true".into()));
        }
        if add.stop_at_metadata {
            form.fields.push(("stopCondition", "MetadataReceived".into()));
        }
        if let Some(ratio) = add.ratio {
            form.fields.push(("ratioLimit", ratio.to_string()));
        }
        if let Some(minutes) = add.minutes {
            form.fields.push(("seedingTimeLimit", minutes.to_string()));
        }
        let text = self.post("torrents/add", &form).await?;
        if text.trim() == "Fails." {
            return Err(ApiError::Status { status: 200, text });
        }
        Ok(())
    }

    pub(crate) async fn info(&self) -> Result<Vec<Torrent>, ApiError> {
        parse(&self.get("torrents/info", &[]).await?)
    }

    pub(crate) async fn files(&self, hash: &str) -> Result<Vec<File>, ApiError> {
        parse(&self.get("torrents/files", &[("hash", hash)]).await?)
    }

    pub(crate) async fn priority(&self, hash: &str, ids: &[usize], priority: u8) -> Result<(), ApiError> {
        let ids: Vec<String> = ids.iter().map(ToString::to_string).collect();
        let form = Form::of(&[("hash", hash), ("id", &ids.join("|")), ("priority", &priority.to_string())]);
        self.post("torrents/filePrio", &form).await.map(drop)
    }

    pub(crate) async fn run(&self, hash: &str, running: bool) -> Result<(), ApiError> {
        let action = match (running, self.v5) {
            (true, true) => "torrents/start",
            (false, true) => "torrents/stop",
            (true, false) => "torrents/resume",
            (false, false) => "torrents/pause",
        };
        self.post(action, &Form::of(&[("hashes", hash)])).await.map(drop)
    }

    pub(crate) async fn delete(&self, hashes: &str, files: bool) -> Result<(), ApiError> {
        let form = Form::of(&[("hashes", hashes), ("deleteFiles", if files { "true" } else { "false" })]);
        self.post("torrents/delete", &form).await.map(drop)
    }

    pub(crate) async fn delete_tag(&self, tag: &str) -> Result<(), ApiError> {
        self.post("torrents/deleteTags", &Form::of(&[("tags", tag)])).await.map(drop)
    }

    pub(crate) async fn nudge(&self, action: &str, hash: &str) -> Result<(), ApiError> {
        self.post(&format!("torrents/{action}"), &Form::of(&[("hashes", hash)])).await.map(drop)
    }

    pub(crate) async fn version(&self) -> Result<String, ApiError> {
        self.get("app/version", &[]).await
    }
}
