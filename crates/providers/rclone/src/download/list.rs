//! `stat`: gets a source's name and size with `lsjson --stat` and `size` before any bytes move.

use std::path::Path;

use rmlx_types::{TaskCtx, TaskError};
use serde_json::Value;

use crate::config::Config;
use crate::progress::{self, Ran};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Found {
    pub is_dir: bool,
    pub size: u64,
}

pub(super) async fn stat(program: &Path, ctx: &TaskCtx, config: &Config, source: &str) -> Result<Found, TaskError> {
    let conf = config.path.display().to_string();
    let lsjson = ["lsjson", "--fast-list", "--stat", "--no-mimetype", "--no-modtime", "--config", &conf, source];
    let size = ["size", "--fast-list", "--json", "--config", &conf, source];
    let capture = async |args: &[&str]| {
        let mut out = String::new();
        let args = args.iter().map(|a| (*a).to_owned()).collect();
        let ran = progress::run(program, ctx, &config.path, args, |line| out.push_str(line)).await?;
        Ok::<(Ran, String), TaskError>((ran, out))
    };
    let (stat, size) = tokio::try_join!(capture(&lsjson), capture(&size))?;
    if let Some(failed) = [&stat.0, &size.0].into_iter().find(|ran| !ran.ok) {
        let error: String = failed.stderr.chars().take(4000).collect();
        let args = [("path", source), ("error", error.as_str())];
        return Err(TaskError::with_args("dl_rclone.stat_failed", &args, error.clone()));
    }
    let json = |text: &str| {
        serde_json::from_str::<Value>(text).map_err(|e| {
            let error = e.to_string();
            TaskError::with_args("dl_rclone.json", &[("error", &error)], error.clone())
        })
    };
    let (stat, size) = (json(&stat.1)?, json(&size.1)?);
    Ok(Found { is_dir: stat["IsDir"].as_bool().unwrap_or(false), size: size["bytes"].as_u64().unwrap_or(0) })
}
