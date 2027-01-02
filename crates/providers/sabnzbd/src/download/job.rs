//! One NZB task's flow. `download`; `Stay`: cleanup plus `-e`'s throttle hold to the task's end; `run`: add, wait for
//! the queue slot, watch; `select`: `-s` file selection; `file_list`: waits for parsing; `files`: the finished files.

use std::sync::Arc;
use std::time::Duration;

use rmlx_types::{
    Answer, DownloadJob, Downloaded, FileEntry, FileKind, FileSet, OptionValue, Prompt, PromptFile, TaskCtx, TaskError,
};

use crate::download::api::{Add, Api, NzbFile};
use crate::download::cleanup::Cleanup;
use crate::download::daemon::failed;
use crate::download::{Sab, fetch, watch};

#[cfg(test)]
mod tests;

pub(crate) async fn download(sab: &Sab, job: &DownloadJob, ctx: &TaskCtx) -> Result<Downloaded, TaskError> {
    if ctx.settings.get("DISABLE_NZB") == Some(OptionValue::Bool(true)) {
        return Err(TaskError::failed("tg_nzb.disabled", "DISABLE_NZB"));
    }
    let session = ctx.cancel.run_until_cancelled(sab.daemon.connect()).await.ok_or(TaskError::Cancelled)??;
    ctx.progress.update_detail(|d| d.engine.clone_from(&session.engine));
    let nzb = ctx
        .cancel
        .run_until_cancelled(fetch::nzb(job, ctx, sab.allow_private_urls))
        .await
        .ok_or(TaskError::Cancelled)??;
    let category = ctx.id.to_string();
    let dir = std::path::absolute(&ctx.folder).unwrap_or_else(|_| ctx.folder.clone());
    session.api.create_category(&category, &dir.to_string_lossy()).await.map_err(failed)?;
    let mut stay = Stay::new(Arc::clone(&session.api), &category);
    let result = run(&session.api, job, ctx, &nzb, &category, &mut stay, sab.delay).await;
    match result {
        Ok(done) => {
            stay.cleanup.remove(false).await;
            Ok(done)
        }
        Err(error) => {
            stay.cleanup.remove(true).await;
            Err(error)
        }
    }
}

struct Stay {
    cleanup: Cleanup,
    par2: Option<rmlx_tools::throttle::Guard>,
}

impl Stay {
    fn new(api: Arc<Api>, category: &str) -> Self {
        Self { cleanup: Cleanup::new(api, category), par2: None }
    }
}

async fn run(
    api: &Api,
    job: &DownloadJob,
    ctx: &TaskCtx,
    nzb: &fetch::Nzb,
    category: &str,
    stay: &mut Stay,
    delay: Duration,
) -> Result<Downloaded, TaskError> {
    let queued = !job.start.is_open();
    let add = Add {
        nzb: nzb.bytes.clone(),
        name: job.opts.name.clone().or_else(|| nzb.name.clone()).unwrap_or_else(|| ctx.id.to_string()),
        password: job
            .opts
            .extract
            .as_ref()
            .and_then(|archive| archive.password.as_ref().map(|password| password.expose().to_owned()))
            .unwrap_or_default(),
        category: category.to_owned(),
        priority: if queued { -2 } else { 0 },
        pp: if job.opts.extract.is_some() { 3 } else { 1 },
    };
    let id = match api.add_file(&add).await {
        Ok(id) => id,
        Err(error) => {
            tracing::warn!(%error, "SABnzbd refused the add");
            return Err(TaskError::failed("tg_nzb.not_added", error.to_string()));
        }
    };
    stay.cleanup.set_id(&id);
    if job.opts.extract.is_some() {
        let setting = match ctx.settings.get("THROTTLE_SERVICES") {
            Some(OptionValue::Str(text)) => Some(text),
            _ => None,
        };
        stay.par2 =
            Some(rmlx_tools::throttle::hold(&["jd"], rmlx_tools::throttle::throttled(setting.as_deref())).await);
    }
    tokio::time::sleep(delay * 2).await;
    if api.queue(Some(&id)).await.map_err(failed)?.is_empty() {
        tokio::time::sleep(delay * 4).await;
        let failed = api
            .history(Some(&id))
            .await
            .map_err(failed)?
            .into_iter()
            .find(|slot| !slot.fail_message.is_empty())
            .map(|slot| slot.fail_message);
        if let Some(message) = failed {
            let error = TaskError::with_args("tg_nzb.failed", &[("error", &message)], message.clone());
            return Err(error);
        }
    }
    if job.opts.select {
        select(api, &id, ctx, delay, queued).await?;
    }
    job.start.wait(ctx).await?;
    if queued {
        api.resume(&id).await.map_err(failed)?;
    }
    watch::run(api, &id, ctx, delay * 12).await?;
    files(ctx)
}

async fn select(api: &Api, id: &str, ctx: &TaskCtx, delay: Duration, queued: bool) -> Result<(), TaskError> {
    if !queued {
        api.pause(id).await.map_err(failed)?;
    }
    let files = file_list(api, id, delay).await?;
    let prompt =
        Prompt::SelectFiles(files.iter().map(|f| PromptFile { path: f.name.clone().into(), size: f.bytes }).collect());
    let chosen = match ctx.ask(prompt).await? {
        Answer::Selected(chosen) if chosen.iter().any(|&i| i < files.len()) => chosen,
        _ => return Err(none_selected()),
    };
    let drop: Vec<String> =
        files.iter().enumerate().filter(|(i, _)| !chosen.contains(i)).map(|(_, f)| f.id.clone()).collect();
    if !drop.is_empty() {
        api.remove_files(id, &drop).await.map_err(failed)?;
    }
    ctx.progress.set_total(files.iter().enumerate().filter(|(i, _)| chosen.contains(i)).map(|(_, f)| f.bytes).sum());
    if !queued {
        api.resume(id).await.map_err(failed)?;
    }
    Ok(())
}

fn none_selected() -> TaskError {
    TaskError::failed("tg_nzb.none_selected", "the answer keeps no file")
}

async fn file_list(api: &Api, id: &str, delay: Duration) -> Result<Vec<NzbFile>, TaskError> {
    let mut waited = Duration::ZERO;
    loop {
        let files = api.files(id).await.map_err(failed)?;
        if !files.is_empty() || waited >= delay * 20 {
            return Ok(files);
        }
        tokio::time::sleep(delay).await;
        waited += delay;
    }
}

fn files(ctx: &TaskCtx) -> Result<Downloaded, TaskError> {
    let mut entries = Vec::new();
    for path in rmlx_tools::files::walk(&ctx.folder).map_err(failed)? {
        let size = std::fs::metadata(&path).map_err(failed)?.len();
        let path = path.strip_prefix(&ctx.folder).map_err(failed)?.to_path_buf();
        entries.push(FileEntry::new(path, size, FileKind::Other));
    }
    let total: u64 = entries.iter().map(|file| file.size).sum();
    ctx.progress.set_total(total);
    ctx.progress.set_done(total);
    ctx.progress.set_speed(0);
    Ok(Downloaded::from(FileSet::from(entries)))
}
