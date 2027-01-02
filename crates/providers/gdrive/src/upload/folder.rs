//! Uploads a file or rebuilds a folder on Drive. `upload`: records the new root folder at once so cancel can delete
//! it; `send`: sets sharing, then deletes the local file unless seeding; `create`: folders.

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};

use rmlx_net::Method;
use rmlx_types::{TaskCtx, UploadJob};
use serde_json::json;

use crate::api::{Drive, DriveError, FOLDER};
use crate::upload::permission;
use crate::upload::resumable::{self, Meta, Meter, with_json};

pub(crate) struct Run<'a> {
    pub ctx: &'a TaskCtx,
    pub job: &'a UploadJob,
    pub name: String,
    pub chunk: u64,
    pub team: bool,
    pub description: String,
}

pub(crate) struct Sent {
    pub id: String,
    pub mime: Option<String>,
    pub files: u32,
    pub folders: u32,
}

pub(crate) async fn upload(
    run: &Run<'_>,
    drive: &mut Drive,
    dest: &str,
    root: &mut Option<String>,
) -> Result<Sent, DriveError> {
    let (job, ctx) = (run.job, run.ctx);
    let mut meter = Meter::new(&ctx.progress);
    if let (true, [entry]) = (job.files.is_single_file(), &job.files.files[..]) {
        let (id, mime) = send(run, drive, &entry.path, &run.name, dest, &mut meter).await?;
        return Ok(Sent { id, mime: Some(mime), files: 1, folders: 0 });
    }
    let top = create(drive, &run.name, dest, run.team).await?;
    *root = Some(top.clone());
    let mut made = HashMap::<PathBuf, String>::new();
    let mut sent = Sent { id: top, mime: None, files: 0, folders: 0 };
    for entry in &job.files.files {
        let under = entry.path.strip_prefix(&job.files.base).unwrap_or(&entry.path);
        let parts: Vec<_> = under.components().filter(|c| matches!(c, Component::Normal(_))).collect();
        let inside = parts.get(1..).filter(|rest| !rest.is_empty()).unwrap_or(&parts);
        let Some((file, dirs)) = inside.split_last() else { continue };
        let (mut at, mut parent) = (PathBuf::new(), sent.id.clone());
        for dir in dirs {
            at.push(dir);
            parent = match made.get(&at) {
                Some(id) => id.clone(),
                None => {
                    let id = create(drive, &dir.as_os_str().to_string_lossy(), &parent, run.team).await?;
                    made.insert(at.clone(), id.clone());
                    sent.folders += 1;
                    id
                }
            };
        }
        drive.auth.reset_rotation();
        meter.next_file();
        send(run, drive, &entry.path, &file.as_os_str().to_string_lossy(), &parent, &mut meter).await?;
        sent.files += 1;
    }
    Ok(sent)
}

async fn send(
    run: &Run<'_>,
    drive: &mut Drive,
    path: &Path,
    name: &str,
    parent: &str,
    meter: &mut Meter<'_>,
) -> Result<(String, String), DriveError> {
    let meta = Meta { name, parent, description: &run.description };
    let (id, mime) = resumable::file(drive, &run.ctx.folder, path, &meta, run.chunk, meter).await?;
    if !run.job.keep_files {
        let _ = tokio::fs::remove_file(run.ctx.folder.join(path)).await;
    }
    if !run.team {
        permission::anyone(drive, &id).await?;
    }
    Ok((id, mime))
}

pub(crate) async fn create(drive: &mut Drive, name: &str, parent: &str, team: bool) -> Result<String, DriveError> {
    let body = json!({
        "name": name, "description": "Uploaded by Mirror-leech-telegram-bot", "mimeType": FOLDER, "parents": [parent],
    })
    .to_string();
    let url = drive.url("/drive/v3/files", &[("supportsAllDrives", "true")])?;
    let made = drive.call(|| with_json(Method::POST, url.clone(), &body)).await?;
    let id = made["id"].as_str().ok_or_else(|| DriveError::local(format!("no id in {made}")))?.to_owned();
    if !team {
        permission::anyone(drive, &id).await?;
    }
    tracing::info!(%name, %id, "created a Drive folder");
    Ok(id)
}
