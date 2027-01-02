//! Downloads one Drive file, resumed on transient errors after a growing wait, Google Docs exported as PDF. `file`,
//! `body`: fetch and write, progress never going backwards; `name`: safe disk name; `kind`; `failure`: error text.

use std::path::Path;
use std::time::Duration;

use rmlx_net::header::{HeaderValue, RANGE};
use rmlx_net::{Method, Request, StatusCode, chain};
use rmlx_tools::files;
use rmlx_types::{FileEntry, FileKind, TaskCtx, TaskError};
use tokio::io::AsyncWriteExt;

use crate::api::{Drive, DriveError, TIMEOUT};
use crate::download::Fail;
use crate::download::walk::Item;

const RETRIES: u32 = 10;

pub(super) fn name(raw: &str, export: bool) -> String {
    let mut name = raw.replace('/', "");
    if export {
        name.push_str(".pdf");
    }
    if name.len() > 255 {
        let ext = Path::new(&name).extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
        let mut cut = 245;
        while !name.is_char_boundary(cut) {
            cut -= 1;
        }
        name = format!("{}{ext}", &name[..cut]);
    }
    files::name(&name)
}

pub(super) async fn file(drive: &mut Drive, item: &Item, ctx: &TaskCtx) -> Result<FileEntry, Fail> {
    let (mut export, mut retries, mut written, mut counted) = (false, 0, 0_u64, 0_u64);
    let mut path = item.dir.join(name(&item.name, false));
    loop {
        let url = if export {
            drive.url(&format!("/drive/v3/files/{}/export", item.id), &[("mimeType", "application/pdf")])
        } else {
            let query = [("supportsAllDrives", "true"), ("acknowledgeAbuse", "true"), ("alt", "media")];
            drive.url(&format!("/drive/v3/files/{}", item.id), &query)
        }
        .map_err(Fail::Fetch)?;
        let resume = written;
        let build = || {
            let mut request = Request::new(Method::GET, url.clone());
            if resume > 0
                && let Ok(range) = HeaderValue::from_str(&format!("bytes={resume}-"))
            {
                request.headers_mut().insert(RANGE, range);
            }
            request
        };
        let error = match drive.send(build).await {
            Ok(response) => {
                if resume > 0 && response.status() != StatusCode::PARTIAL_CONTENT {
                    written = 0;
                }
                match body(response, &ctx.folder.join(&path), &mut written, &mut counted, ctx).await? {
                    None => return Ok(FileEntry::new(path, written, kind(&item.mime))),
                    Some(error) => error,
                }
            }
            Err(error) => error,
        };
        if error.transient() && retries < RETRIES {
            retries += 1;
            tracing::warn!(%error, retries, "trying again");
            tokio::time::sleep(Duration::from_secs(u64::from(retries - 1))).await;
            continue;
        }
        if error.reason == "fileNotDownloadable" && item.mime.contains("document") && !export {
            export = true;
            written = 0;
            path = item.dir.join(name(&item.name, true));
            continue;
        }
        if matches!(error.reason.as_str(), "downloadQuotaExceeded" | "dailyLimitExceeded") && drive.auth.rotate() {
            tracing::info!(reason = %error.reason, "trying again");
            written = 0;
            continue;
        }
        return Err(Fail::Fetch(error));
    }
}

async fn body(
    mut response: rmlx_net::Response,
    full: &Path,
    written: &mut u64,
    counted: &mut u64,
    ctx: &TaskCtx,
) -> Result<Option<DriveError>, Fail> {
    let disk = |e: std::io::Error| {
        let text = e.to_string();
        Fail::Task(TaskError::with_args("dl_gdrive.write", &[("error", &text)], text.clone()))
    };
    let mut options = tokio::fs::OpenOptions::new();
    if *written == 0 {
        options.write(true).create(true).truncate(true);
    } else {
        options.append(true);
    }
    let mut file = options.open(full).await.map_err(disk)?;
    loop {
        let chunk = match tokio::time::timeout(TIMEOUT, response.chunk()).await {
            Err(_) => return Ok(Some(DriveError::network("no data in 60 s".into()))),
            Ok(Err(e)) => return Ok(Some(DriveError::network(chain(&e)))),
            Ok(Ok(None)) => break,
            Ok(Ok(Some(chunk))) => chunk,
        };
        file.write_all(&chunk).await.map_err(disk)?;
        *written += chunk.len() as u64;
        if *written > *counted {
            ctx.progress.advance(*written - *counted);
            *counted = *written;
        }
    }
    file.flush().await.map_err(disk)?;
    Ok(None)
}

fn kind(mime: &str) -> FileKind {
    match mime.split('/').next() {
        Some("video") => FileKind::Video,
        Some("audio") => FileKind::Audio,
        Some("image") => FileKind::Image,
        _ => FileKind::Other,
    }
}

pub(super) fn failure(error: &DriveError) -> TaskError {
    let text = error.to_string();
    if text.contains("downloadQuotaExceeded") {
        return TaskError::failed("dl_gdrive.quota", text);
    }
    if error.not_found() {
        return TaskError::failed("dl_gdrive.not_found", text);
    }
    TaskError::with_args("dl_gdrive.failed", &[("error", &text)], text.clone())
}

#[cfg(test)]
mod tests {
    use super::name;

    #[test]
    fn long_names_keep_their_extension_and_exports_get_pdf() {
        assert_eq!(name("a/b.mkv", false), "ab.mkv");
        assert_eq!(name("Notes", true), "Notes.pdf");
        let long = format!("{}.mkv", "é".repeat(200));
        let cut = name(&long, false);
        assert!(cut.len() <= 255 && cut.ends_with(".mkv"), "{cut}");
    }
}
