//! The link to an upload: a Drive id from `lsjson`, otherwise `rclone link`; any failure but cancel only loses the
//! link. `link`, `drive_id`, `capture`.

use std::path::Path;

use rmlx_types::{TaskCtx, TaskError};
use serde_json::Value;

use crate::config::Config;
use crate::progress;

pub(crate) struct Uploaded<'a> {
    pub remote: &'a str,
    pub path: &'a str,
    pub name: &'a str,
    pub folder: bool,
}

pub(crate) async fn link(
    program: &Path,
    ctx: &TaskCtx,
    config: &Config,
    item: &Uploaded<'_>,
) -> Result<Option<String>, TaskError> {
    let conf = config.path.display().to_string();
    let destination = format!("{}:{}", item.remote, item.path);
    if config.get(item.remote, "type") != Some("drive") {
        let out = capture(program, ctx, config, &["link", "--config", &conf, &destination]).await?;
        return Ok(out.map(|link| link.trim().to_owned()).filter(|link| !link.is_empty()));
    }
    let listed = match (item.folder, item.path.rsplit_once('/')) {
        (true, Some((parent, _))) => format!("{}:{parent}", item.remote),
        (true, None) => format!("{}:", item.remote),
        (false, _) => destination,
    };
    let args = ["lsjson", "--fast-list", "--no-mimetype", "--no-modtime", "--config", &conf, &listed];
    let Some(out) = capture(program, ctx, config, &args).await? else { return Ok(None) };
    let id = drive_id(&out, item.name);
    if id.is_none() {
        tracing::error!(path = %listed, name = item.name, "no drive id in lsjson");
    }
    Ok(id.map(|id| {
        if item.folder {
            format!("https://drive.google.com/drive/folders/{id}")
        } else {
            format!("https://drive.google.com/uc?id={id}&export=download")
        }
    }))
}

fn drive_id(lsjson: &str, name: &str) -> Option<String> {
    let entries: Vec<Value> = serde_json::from_str(lsjson).ok()?;
    let entry = entries.into_iter().find(|entry| entry["Path"] == name)?;
    entry["ID"].as_str().map(str::to_owned)
}

async fn capture(program: &Path, ctx: &TaskCtx, config: &Config, args: &[&str]) -> Result<Option<String>, TaskError> {
    let mut out = String::new();
    let args = args.iter().map(|a| (*a).to_owned()).collect();
    match progress::run(program, ctx, &config.path, args, |line| out.push_str(line)).await {
        Ok(ran) if ran.ok => Ok(Some(out)),
        Ok(ran) => {
            tracing::error!(stderr = %ran.stderr, "while getting the link");
            Ok(None)
        }
        Err(TaskError::Cancelled) => Err(TaskError::Cancelled),
        Err(error) => {
            tracing::error!(%error, "while getting the link");
            Ok(None)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::drive_id;

    #[test]
    fn the_id_comes_from_the_entry_named_after_the_upload() {
        let listed = r#"[
{"Path":"show","Name":"show","Size":-1,"IsDir":true,"ID":"1AbC"},
{"Path":"show.mkv","Name":"show.mkv","Size":10,"IsDir":false,"ID":"1XyZ"}
]"#;
        assert_eq!(drive_id(listed, "show").as_deref(), Some("1AbC"));
        assert_eq!(drive_id(listed, "other"), None);
        assert_eq!(drive_id("not json", "show"), None);
    }
}
