//! `STOP_DUPLICATE`: fails a Drive mirror during download when the destination already holds its name. `applies`:
//! whether to check; `found`: the failure naming copies once the download is named; `check`: the same for a known
//! name.

use std::time::Duration;

use rmlx_types::{Destination, FileSet, OptionValue, Role, TaskCtx, TaskError, TaskSpec, UploadJob, Uploader, names};
use tracing::warn;

use crate::registry::Registry;

const POLL: Duration = Duration::from_millis(250);

fn applies(spec: &TaskSpec, ctx: &TaskCtx) -> bool {
    let drive = match &spec.dest {
        Destination::GDrive { id, .. } => !id.as_deref().is_some_and(|id| id.starts_with("mtp:")),
        _ => false,
    };
    drive
        && !spec.opts.select
        && spec.opts.folder.is_none()
        && matches!(ctx.settings.get("STOP_DUPLICATE"), Some(OptionValue::Bool(true)))
}

pub(super) async fn found(
    uploaders: &Registry<dyn Uploader>,
    spec: &TaskSpec,
    role: Role,
    ctx: &TaskCtx,
) -> Option<TaskError> {
    if !applies(spec, ctx) {
        return None;
    }
    let name = loop {
        tokio::time::sleep(POLL).await;
        let name = ctx.progress.snapshot().detail.name;
        if !name.is_empty() && !name.starts_with("[METADATA]") {
            break name;
        }
    };
    check(uploaders, spec, role, ctx, name).await
}

pub(super) async fn check(
    uploaders: &Registry<dyn Uploader>,
    spec: &TaskSpec,
    role: Role,
    ctx: &TaskCtx,
    name: String,
) -> Option<TaskError> {
    let uploader = match uploaders.uploader(spec) {
        Ok(uploader) if applies(spec, ctx) && !name.is_empty() => uploader,
        _ => return None,
    };
    let name = if spec.opts.compress.is_some() {
        format!("{name}.zip")
    } else if spec.opts.extract.is_some() {
        names::base_name(&name)?.to_owned()
    } else {
        name
    };
    let job = UploadJob::new(spec, role, FileSet::default(), name.clone(), false);
    match uploader.existing(&name, &job, ctx).await {
        Ok(links) if !links.is_empty() => {
            let args = vec![("count".to_owned(), links.len().to_string())];
            Some(TaskError::Failed { key: "pipeline.duplicate".into(), args, detail: name, links })
        }
        Ok(_) => None,
        Err(error) => {
            warn!(%error, "the duplicate check failed");
            None
        }
    }
}
