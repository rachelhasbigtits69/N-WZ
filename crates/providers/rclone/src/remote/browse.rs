//! The browser behind the `rcl` pickers. `browse`: a config's remotes (not `combine`) or a path's entries, the core
//! having checked access; `args`: the `lsjson` command; `entries`: parses and sorts them.

use rmlx_types::{Entry, EntryKind, Role, TaskCtx, TaskError, UserId};
use serde_json::Value;

use crate::config::{self, Config, Target};
use crate::progress;
use crate::remote::RcloneRemote;

pub(super) async fn browse(
    remote: &RcloneRemote,
    path: &str,
    kind: EntryKind,
    role: Role,
    ctx: &TaskCtx,
) -> Result<Vec<Entry>, TaskError> {
    let own = path.starts_with(config::OWN);
    if path.is_empty() || path == config::OWN {
        let config = Config::open(ctx, own, !own, UserId(0)).await?;
        let prefix = if own { config::OWN } else { "" };
        return Ok(config
            .remotes()
            .filter(|section| *section != "combine")
            .map(|section| Entry {
                name: section.to_owned(),
                id: format!("{prefix}{section}:"),
                folder: true,
                size: None,
                mime: None,
            })
            .collect());
    }
    let target = Target::parse(path)
        .ok_or_else(|| TaskError::with_args("dl_rclone.bad_path", &[("path", path)], "no remote:path"))?;
    let config = Config::load(ctx, &target, !target.own, UserId(0), role).await?;
    let conf = config.path.display().to_string();
    let mut json = String::new();
    let ran = progress::run(&remote.program, ctx, &config.path, args(kind, &conf, &target), |line| {
        json.push_str(line);
    })
    .await?;
    if !ran.ok {
        let error: String = ran.stderr.chars().take(4000).collect();
        return Err(TaskError::with_args("dl_rclone.failed", &[("error", error.as_str())], error.clone()));
    }
    let prefix = if target.own { config::OWN } else { "" };
    entries(prefix, &target.remote, &target.path, &json)
}

fn args(kind: EntryKind, conf: &str, target: &Target) -> Vec<String> {
    let mut args = vec!["lsjson".to_owned()];
    match kind {
        EntryKind::Folders => args.push("--dirs-only".to_owned()),
        EntryKind::Files => args.push("--files-only".to_owned()),
        EntryKind::Both => {}
    }
    args.extend(["--fast-list", "--no-mimetype", "--no-modtime", "--config", conf].into_iter().map(str::to_owned));
    args.push(format!("{}:{}", target.remote, target.path));
    args
}

fn entries(prefix: &str, remote: &str, path: &str, json: &str) -> Result<Vec<Entry>, TaskError> {
    let mut items: Vec<Value> = serde_json::from_str(json).map_err(|e| {
        let error = e.to_string();
        TaskError::with_args("dl_rclone.json", &[("error", error.as_str())], error.clone())
    })?;
    items.sort_by(|a, b| a["Path"].as_str().unwrap_or("").cmp(b["Path"].as_str().unwrap_or("")));
    Ok(items
        .into_iter()
        .map(|item| {
            let name = item["Path"].as_str().unwrap_or_default().to_owned();
            let id = if path.is_empty() {
                format!("{prefix}{remote}:{name}")
            } else {
                format!("{prefix}{remote}:{path}/{name}")
            };
            let folder = item["IsDir"].as_bool().unwrap_or(false);
            Entry {
                name,
                id,
                folder,
                size: (!folder).then(|| item["Size"].as_i64().and_then(|size| u64::try_from(size).ok())).flatten(),
                mime: None,
            }
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use rmlx_types::Entry;

    use super::{Target, args, entries};

    #[test]
    fn two_items_under_a_config_path_keep_their_prefix() {
        let json = r#"[
            {"Path": "Film B", "Name": "Film B", "Size": 1024, "IsDir": false},
            {"Path": "Sub", "Name": "Sub", "Size": -1, "IsDir": true}
        ]"#;
        let out = entries("mrcc:", "gd", "Films", json).unwrap();
        assert_eq!(
            out,
            vec![
                Entry {
                    name: "Film B".into(),
                    id: "mrcc:gd:Films/Film B".into(),
                    folder: false,
                    size: Some(1024),
                    mime: None
                },
                Entry { name: "Sub".into(), id: "mrcc:gd:Films/Sub".into(), folder: true, size: None, mime: None },
            ]
        );
        let root = entries("", "gd", "", json).unwrap();
        assert_eq!(root[1].id, "gd:Sub");
    }

    #[test]
    fn the_argument_list_for_files() {
        let target = Target::parse("gd:Films").unwrap();
        assert_eq!(
            args(rmlx_types::EntryKind::Files, "rclone.conf", &target),
            vec![
                "lsjson",
                "--files-only",
                "--fast-list",
                "--no-mimetype",
                "--no-modtime",
                "--config",
                "rclone.conf",
                "gd:Films"
            ]
        );
    }
}
