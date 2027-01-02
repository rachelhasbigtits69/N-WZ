//! `/uphoster`: uploads a task's files to several file hosts at once. `names`: hosts from `UPHOSTER_SERVICE`; `known`:
//! every host to choose from, uploader plugins included; `check`: refuses hosts missing their plugin or token at
//! submit; `upload`: fans out, fails only if every host fails, and no host may move or delete the shared files;
//! `detail`: a failed host's error text.

use std::collections::BTreeMap;
use std::pin::pin;
use std::sync::Arc;
use std::time::Duration;

use futures_util::future::{Either, join_all, select};
use rmlx_types::{
    Accept, Destination, Link, OptionValue, Progress, Settings, TaskCtx, TaskError, UploadJob, Uploaded, Uploader,
};
use tokio::time::interval;

use crate::access::gates::Refusal;
use crate::registry::Registry;

const HOSTS: &[(&str, &str, &[&str])] = &[
    ("gofile", "Gofile", &["GOFILE_TOKEN", "GOFILE_FOLDER_ID", "GOFILE_AUTO_CREATE_FOLDER"]),
    ("buzzheavier", "BuzzHeavier", &["BUZZHEAVIER_TOKEN", "BUZZHEAVIER_FOLDER_ID"]),
    ("pixeldrain", "PixelDrain", &["PIXELDRAIN_KEY"]),
    ("devuploads", "DevUploads", &["DEVUPLOADS_KEY", "DEVUPLOADS_FOLDER"]),
    ("vikingfile", "VikingFile", &["VIKINGFILE_HASH", "VIKINGFILE_FOLDER"]),
    ("streamtape", "Streamtape", &["STREAMTAPE_LOGIN", "STREAMTAPE_KEY"]),
];

pub(crate) fn names(settings: &dyn Settings) -> Vec<String> {
    let listed = match settings.get("UPHOSTER_SERVICE") {
        Some(OptionValue::Str(text)) if text.split(',').any(|name| !name.trim().is_empty()) => text,
        _ => "gofile".to_owned(),
    };
    listed.split(',').map(str::trim).filter(|name| !name.is_empty()).map(str::to_owned).collect()
}

pub(crate) fn known(uploaders: &Registry<dyn Uploader>) -> Vec<String> {
    let mut known: Vec<String> = HOSTS.iter().map(|(id, _, _)| (*id).to_owned()).collect();
    for plugin in uploaders.enabled().filter(|u| u.plugin()) {
        if !known.iter().any(|id| id == plugin.id()) {
            known.push(plugin.id().to_owned());
        }
    }
    known
}

fn display(name: &str) -> String {
    if let Some((_, display, _)) = HOSTS.iter().find(|(id, _, _)| *id == name) {
        return (*display).to_owned();
    }
    let mut chars = name.chars();
    chars.next().map(char::to_uppercase).into_iter().flatten().chain(chars).collect()
}

pub(crate) fn check(
    names: &[String],
    uploaders: &Registry<dyn Uploader>,
    settings: &dyn Settings,
) -> Result<(), Refusal> {
    for name in names {
        if !uploaders.enabled().any(|u| u.id() == name) {
            return Err(Refusal::new("gate.no_host_plugin", &[("plugin", display(name))]));
        }
        let (key, refusal) = match name.as_str() {
            "gofile" => ("GOFILE_TOKEN", "gate.no_gofile_token"),
            "buzzheavier" => ("BUZZHEAVIER_TOKEN", "gate.no_buzzheavier_token"),
            "pixeldrain" => ("PIXELDRAIN_KEY", "gate.no_pixeldrain_key"),
            _ => continue,
        };
        if !matches!(settings.get(key), Some(OptionValue::Str(token)) if !token.is_empty()) {
            return Err(Refusal::new(refusal, &[]));
        }
    }
    Ok(())
}

struct Host {
    display: String,
    uploader: Arc<dyn Uploader>,
    job: UploadJob,
    ctx: TaskCtx,
}

pub(crate) async fn upload(
    uploaders: &Registry<dyn Uploader>,
    job: &UploadJob,
    names: &[String],
    ctx: &TaskCtx,
) -> Result<Uploaded, TaskError> {
    let mut started: Vec<Host> = Vec::new();
    let mut failed: Vec<(String, String)> = Vec::new();
    for name in names {
        let listed = HOSTS.iter().find(|(id, _, _)| *id == name);
        let (display, keys) = (display(name), listed.map_or(&[][..], |&(_, _, keys)| keys));
        let params: BTreeMap<String, OptionValue> =
            keys.iter().filter_map(|key| ctx.settings.get(key).map(|value| ((*key).to_owned(), value))).collect();
        let dest = Destination::Ext { provider: name.clone(), params };
        let uploader = match uploaders
            .pick(Some(name), |u| if listed.is_some() || u.plugin() { u.accepts(&dest) } else { Accept::No })
        {
            Ok(uploader) => uploader,
            Err(error) => {
                failed.push((display, error.to_string()));
                continue;
            }
        };
        started.push(Host {
            display,
            uploader,
            job: UploadJob { dest, keep_files: true, ..job.clone() },
            ctx: TaskCtx { progress: Arc::new(Progress::default()), ..ctx.clone() },
        });
    }
    let every = async { join_all(started.iter().map(|host| host.uploader.upload(&host.job, &host.ctx))).await };
    let mut every = pin!(every);
    let mut tick = interval(Duration::from_secs(1));
    let results = loop {
        match select(every.as_mut(), pin!(tick.tick())).await {
            Either::Left((results, _)) => break results,
            Either::Right((_, _)) => {
                let snapshots: Vec<_> = started.iter().map(|host| host.ctx.progress.snapshot()).collect();
                let count = snapshots.len() as u64;
                ctx.progress.set_total(job.files.total_size());
                ctx.progress.set_done(snapshots.iter().map(|s| s.done).sum::<u64>() / count.max(1));
                ctx.progress.set_speed(snapshots.iter().map(|s| s.speed).sum());
            }
        }
    };
    let mut worked: Vec<(&str, Uploaded)> = Vec::new();
    for (host, result) in started.iter().zip(results) {
        match result {
            Ok(uploaded) => worked.push((&host.display, uploaded)),
            Err(TaskError::Cancelled) => return Err(TaskError::Cancelled),
            Err(error) => failed.push((host.display.clone(), detail(&error))),
        }
    }
    let Some((_, first)) = worked.first() else {
        return Err(TaskError::failed("pipeline.hosts_failed", "every host failed"));
    };
    let links = worked
        .iter()
        .filter_map(|(display, uploaded)| {
            uploaded.links.first().map(|link| Link { name: format!("{display} Link"), ..link.clone() })
        })
        .collect();
    Ok(Uploaded { links, failed, ..first.clone() })
}

fn detail(error: &TaskError) -> String {
    match error {
        TaskError::Failed { detail, .. } => detail.clone(),
        _ => error.to_string(),
    }
}

#[cfg(test)]
mod tests;
