//! Duplicate search in the destination folder. `search`: matches by escaped name; `links`: their Drive, Index and View
//! links; `escape`.

use rmlx_net::{Method, Request};
use rmlx_types::{Link, LinkKind};
use serde::Deserialize;

use crate::api::{Drive, DriveError, FOLDER};
use crate::upload::{file_link, folder_link};

const SHORTCUT: &str = "application/vnd.google-apps.shortcut";

pub(crate) fn escape(name: &str) -> String {
    let mut out = name.to_owned();
    for special in ["\\", "'", "\"", r"\a", r"\b", r"\f", r"\n", r"\r", r"\t"] {
        out = out.replace(special, &format!("\\{special}"));
    }
    out.trim().to_owned()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Found {
    id: String,
    name: String,
    mime_type: String,
    size: Option<String>,
}

#[derive(Deserialize)]
struct Page {
    #[serde(default)]
    files: Vec<Found>,
}

pub(crate) async fn search(drive: &mut Drive, dir: &str, name: &str, index: &str) -> Result<Vec<Link>, DriveError> {
    let name = escape(name);
    let fields = "files(id, name, mimeType, size)";
    let (q, query): (String, Vec<(&str, &str)>) = if dir.len() > 23 {
        let q = format!("'{dir}' in parents and name = '{name}' and trashed = false");
        (q, vec![("supportsAllDrives", "true"), ("includeItemsFromAllDrives", "true"), ("pageSize", "150")])
    } else if dir == "root" {
        (format!("name = '{name}' and trashed = false and 'me' in owners"), vec![("pageSize", "200")])
    } else {
        let q = format!("name = '{name}' and trashed = false");
        let shared = [("supportsAllDrives", "true"), ("includeItemsFromAllDrives", "true"), ("driveId", dir)];
        (q, [&shared[..], &[("corpora", "drive"), ("pageSize", "150")]].concat())
    };
    let mut pairs = vec![("q", q.as_str()), ("spaces", "drive"), ("fields", fields), ("orderBy", "folder, name asc")];
    pairs.extend(query);
    let url = drive.url("/drive/v3/files", &pairs)?;
    let value = drive.call(|| Request::new(Method::GET, url.clone())).await?;
    let page: Page = serde_json::from_value(value).map_err(|e| DriveError::local(e.to_string()))?;
    Ok(page.files.into_iter().flat_map(|found| links(found, index)).collect())
}

fn links(found: Found, index: &str) -> Vec<Link> {
    let link = |url: String, kind| Link { name: found.name.clone(), url, kind, size: None };
    let folder = found.mime_type == FOLDER || found.mime_type == SHORTCUT;
    let size = found.size.as_deref().and_then(|s| s.parse().ok()).or(Some(0)).filter(|_| !folder);
    let drive = if folder { folder_link(&found.id) } else { file_link(&found.id) };
    let mut out = vec![Link { size, ..link(drive, LinkKind::Cloud) }];
    if !index.is_empty() && found.mime_type != SHORTCUT {
        let url = format!("{index}findpath?id={}", found.id);
        if !folder && ["image", "video", "audio"].iter().any(|kind| found.mime_type.starts_with(kind)) {
            out.push(link(url.clone(), LinkKind::Index));
            out.push(link(format!("{url}&view=true"), LinkKind::View));
        } else {
            out.push(link(url, LinkKind::Index));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::escape;

    #[test]
    fn quotes_and_backslashes_are_escaped_as_wzml_x_does() {
        assert_eq!(escape(" it's \"x\" "), r#"it\'s \"x\""#);
        assert_eq!(escape(r"a\b"), r"a\\\b");
    }
}
