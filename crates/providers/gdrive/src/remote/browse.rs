//! Folder browser for the Drive picker and cleanup. `browse`; `drives`: root and shared drives; `children`: a folder's
//! items by kind.

use rmlx_net::{Method, Request};
use rmlx_types::{Entry, EntryKind, TaskCtx, TaskError};
use serde::Deserialize;

use crate::api::{Drive, DriveError, FOLDER, Meta};
use crate::auth;
use crate::remote::DriveRemote;
use crate::remote::search;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Page {
    #[serde(default)]
    files: Vec<Meta>,
    next_page_token: Option<String>,
}

#[derive(Deserialize)]
struct Drives {
    #[serde(default)]
    drives: Vec<Shared>,
}

#[derive(Deserialize)]
struct Shared {
    id: String,
    name: String,
}

pub(super) async fn browse(
    remote: &DriveRemote,
    link: &str,
    kind: EntryKind,
    ctx: &TaskCtx,
) -> Result<Vec<Entry>, TaskError> {
    let (route, rest) = auth::route(link);
    let prefix = &link[..link.len() - rest.len()];
    let mut drive = remote.drive(route, ctx).await?;
    if rest.is_empty() {
        return drives(&mut drive, prefix).await;
    }
    let id = auth::file_id(rest).ok_or_else(|| TaskError::failed("dl_gdrive.bad_link", "no Drive id in the link"))?;
    let files = children(&mut drive, &id, kind).await.map_err(failed)?;
    if files.is_empty()
        && id != "root"
        && let Ok(meta) = drive.metadata(&id).await
        && meta.mime_type != FOLDER
    {
        return Ok(vec![search::entry(&meta, prefix)]);
    }
    Ok(files.iter().map(|file| search::entry(file, prefix)).collect())
}

async fn drives(drive: &mut Drive, prefix: &str) -> Result<Vec<Entry>, TaskError> {
    let url = drive.url("/drive/v3/drives", &[("pageSize", "100")]).map_err(failed)?;
    let value = drive.call(|| Request::new(Method::GET, url.clone())).await.map_err(failed)?;
    let page: Drives = serde_json::from_value(value).map_err(|e| failed(DriveError::local(e.to_string())))?;
    let mut entries = Vec::new();
    if !drive.auth.uses_accounts() {
        entries.push(Entry {
            name: "root".to_owned(),
            id: format!("{prefix}root"),
            folder: true,
            size: None,
            mime: Some(FOLDER.to_owned()),
        });
    }
    entries.extend(page.drives.into_iter().map(|shared| Entry {
        name: shared.name,
        id: format!("{prefix}{}", shared.id),
        folder: true,
        size: None,
        mime: Some(FOLDER.to_owned()),
    }));
    Ok(entries)
}

async fn children(drive: &mut Drive, folder: &str, kind: EntryKind) -> Result<Vec<Meta>, DriveError> {
    let q = match kind {
        EntryKind::Both => format!("'{folder}' in parents and trashed = false"),
        EntryKind::Folders => format!("'{folder}' in parents and mimeType = '{FOLDER}' and trashed = false"),
        EntryKind::Files => format!("'{folder}' in parents and mimeType != '{FOLDER}' and trashed = false"),
    };
    let (mut items, mut page) = (Vec::new(), None::<String>);
    loop {
        let mut query = vec![
            ("supportsAllDrives", "true"),
            ("includeItemsFromAllDrives", "true"),
            ("q", q.as_str()),
            ("spaces", "drive"),
            ("pageSize", "200"),
            ("fields", "nextPageToken, files(id, name, mimeType, size, shortcutDetails)"),
            ("orderBy", "folder, name"),
        ];
        if let Some(page) = &page {
            query.push(("pageToken", page));
        }
        let url = drive.url("/drive/v3/files", &query)?;
        let value = drive.call(|| Request::new(Method::GET, url.clone())).await?;
        let next: Page = serde_json::from_value(value).map_err(|e| DriveError::local(e.to_string()))?;
        items.extend(next.files);
        page = next.next_page_token;
        if page.is_none() {
            return Ok(items);
        }
    }
}

fn failed(error: DriveError) -> TaskError {
    let text = error.to_string();
    TaskError::with_args("dl_gdrive.failed", &[("error", &text)], text.clone())
}
