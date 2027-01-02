//! Drive name search for listing. `search`, `list`: one page of results; `entry`: keeps the credential prefix on ids;
//! `params`: builds the query and scope.

use rmlx_net::{Method, Request};
use rmlx_types::{Entry, EntryKind, RemoteQuery, TaskCtx, TaskError};
use serde::Deserialize;

use crate::api::{Drive, DriveError, FOLDER, Meta};
use crate::auth;
use crate::remote::DriveRemote;
use crate::upload::duplicate::escape;

#[derive(Deserialize)]
struct Page {
    #[serde(default)]
    files: Vec<Meta>,
}

pub(super) async fn search(remote: &DriveRemote, query: &RemoteQuery, ctx: &TaskCtx) -> Result<Vec<Entry>, TaskError> {
    let (route, rest) = auth::route(&query.drive);
    let dir_id = if rest.is_empty() { "root" } else { rest };
    let prefix = &query.drive[..query.drive.len() - rest.len()];
    let mut drive = remote.drive(route, ctx).await?;
    let pairs = params(&query.text, query.kind, dir_id, query.recursive);
    let files = match list(&mut drive, &pairs).await {
        Ok(files) => files,
        Err(error) => {
            tracing::error!(%error, "Drive search failed");
            Vec::new()
        }
    };
    Ok(files.iter().map(|file| entry(file, prefix)).collect())
}

async fn list(drive: &mut Drive, pairs: &[(&'static str, String)]) -> Result<Vec<Meta>, DriveError> {
    let query: Vec<(&str, &str)> = pairs.iter().map(|(key, value)| (*key, value.as_str())).collect();
    let url = drive.url("/drive/v3/files", &query)?;
    let value = drive.call(|| Request::new(Method::GET, url.clone())).await?;
    let page: Page = serde_json::from_value(value).map_err(|e| DriveError::local(e.to_string()))?;
    Ok(page.files)
}

pub(super) fn entry(file: &Meta, prefix: &str) -> Entry {
    Entry {
        name: file.name.clone(),
        id: format!("{prefix}{}", file.id),
        folder: file.mime_type == FOLDER,
        size: file.size.as_deref().and_then(|s| s.parse().ok()),
        mime: Some(file.mime_type.clone()),
    }
}

fn params(text: &str, kind: EntryKind, dir_id: &str, recursive: bool) -> Vec<(&'static str, String)> {
    let recursive = recursive && dir_id.len() <= 23;
    let text = escape(text);
    let mut q = String::new();
    for word in text.split_whitespace() {
        q.push_str("name contains '");
        q.push_str(word);
        q.push_str("' and ");
    }
    match kind {
        EntryKind::Files => {
            q.push_str("mimeType != '");
            q.push_str(FOLDER);
            q.push_str("' and ");
        }
        EntryKind::Folders => {
            q.push_str("mimeType = '");
            q.push_str(FOLDER);
            q.push_str("' and ");
        }
        EntryKind::Both => {}
    }
    q.push_str("trashed = false");
    if recursive && dir_id == "root" {
        vec![
            ("q", format!("{q} and 'me' in owners")),
            ("pageSize", "200".to_owned()),
            ("spaces", "drive".to_owned()),
            ("fields", "files(id, name, mimeType, size, parents)".to_owned()),
            ("orderBy", "folder, name asc".to_owned()),
        ]
    } else if recursive {
        vec![
            ("supportsAllDrives", "true".to_owned()),
            ("includeItemsFromAllDrives", "true".to_owned()),
            ("driveId", dir_id.to_owned()),
            ("q", q),
            ("spaces", "drive".to_owned()),
            ("pageSize", "150".to_owned()),
            ("fields", "files(id, name, mimeType, size, driveId, parents)".to_owned()),
            ("corpora", "drive".to_owned()),
            ("orderBy", "folder, name asc".to_owned()),
        ]
    } else {
        vec![
            ("supportsAllDrives", "true".to_owned()),
            ("includeItemsFromAllDrives", "true".to_owned()),
            ("q", format!("'{dir_id}' in parents and {q}")),
            ("spaces", "drive".to_owned()),
            ("pageSize", "150".to_owned()),
            ("fields", "files(id, name, mimeType, size)".to_owned()),
            ("orderBy", "folder, name asc".to_owned()),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::params;
    use rmlx_types::EntryKind;

    fn value(pairs: &[(&'static str, String)], key: &str) -> String {
        pairs.iter().find(|(k, _)| *k == key).map_or(String::new(), |(_, v)| v.clone())
    }

    #[test]
    fn queries_match_wzmlx() {
        let root = params("ubuntu iso", EntryKind::Files, "root", true);
        assert_eq!(
            value(&root, "q"),
            "name contains 'ubuntu' and name contains 'iso' and \
             mimeType != 'application/vnd.google-apps.folder' and trashed = false and 'me' in owners"
        );
        assert_eq!(value(&root, "pageSize"), "200");

        let long = "a".repeat(33);
        let folder = params("ubuntu iso", EntryKind::Files, &long, true);
        assert_eq!(
            value(&folder, "q"),
            format!(
                "'{long}' in parents and name contains 'ubuntu' and name contains 'iso' and \
                 mimeType != 'application/vnd.google-apps.folder' and trashed = false"
            )
        );

        let shared = "d".repeat(19);
        let drive = params("ubuntu", EntryKind::Folders, &shared, true);
        assert_eq!(value(&drive, "driveId"), shared);
        assert_eq!(value(&drive, "corpora"), "drive");
        assert!(value(&drive, "q").contains("mimeType = 'application/vnd.google-apps.folder'"));

        let quoted = params("it's", EntryKind::Both, "root", false);
        assert_eq!(value(&quoted, "q"), r"'root' in parents and name contains 'it\'s' and trashed = false");
    }
}
