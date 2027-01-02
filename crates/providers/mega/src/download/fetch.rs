//! Fetches a MEGA link into the task folder. `fetch`, `run`: log in if configured and resolve the node; `folder_node`:
//! the folder or named subfolder; `download`: up to five tries; `size`, `handle`: node size and base64 handle;
//! `collect`: the downloaded files.

use std::io;
use std::path::Path;

use mega_rs::{Error, MegaApi, Node};
use rmlx_tools::files;
use rmlx_types::{DownloadJob, FileEntry, FileKind, FileSet, Secret, TaskCtx, TaskError};

use super::link::Kind;
use super::retry;
use crate::session::{self, Session, account, end, follow, wait};

pub(super) async fn fetch(job: &DownloadJob, ctx: &TaskCtx, link: &str, kind: Kind) -> Result<FileSet, TaskError> {
    let main = Session::open(&ctx.folder, "main").await?;
    super::engine(&main, ctx)?;
    let folder = match kind {
        Kind::File => None,
        Kind::Folder { .. } => Some(Session::open(&ctx.folder, "folder").await?),
    };
    let account = account(|key| ctx.settings.get(key));
    let got = run(&main, folder.as_ref(), account.as_ref(), job, ctx, link, &kind).await;
    if let Some(folder) = folder {
        folder.close().await;
    }
    end(main, account.is_some()).await;
    let name = got?;
    let folder = ctx.folder.clone();
    tokio::task::spawn_blocking(move || collect(&folder, &name))
        .await
        .map_err(|e| session::internal(&e))?
        .map_err(|e| session::internal(&e))
}

async fn run(
    main: &Session,
    folder: Option<&Session>,
    account: Option<&(String, Secret)>,
    job: &DownloadJob,
    ctx: &TaskCtx,
    link: &str,
    kind: &Kind,
) -> Result<String, TaskError> {
    let main = main.api()?;
    if let Some((email, password)) = account {
        wait(ctx, main.login(email, password.expose())).await?;
    }
    let (api, node) = match (kind, folder) {
        (Kind::Folder { sub }, Some(folder)) => {
            let folder = folder.api()?;
            (folder, folder_node(main, folder, account.is_some(), ctx, link, sub.as_deref()).await?)
        }
        _ => {
            if account.is_some() {
                wait(ctx, main.fetch_nodes()).await?;
            }
            let node = ctx.cancel.run_until_cancelled(main.public_node(link)).await.ok_or(TaskError::Cancelled)?;
            let node = node.map_err(|e| {
                tracing::error!(error = %e, "MEGA public node");
                TaskError::failed("tg_mega.unresolved", e.to_string())
            })?;
            (main, node)
        }
    };
    let name = match job.opts.name.as_deref().filter(|n| !n.is_empty()).unwrap_or(node.name.as_str()) {
        "" => format!("MEGA_Download_{:010x}", ctx.id.0),
        name => files::name(name),
    };
    ctx.progress.set_total(size(&node));
    ctx.progress.update_detail(|d| d.name.clone_from(&name));
    download(api, &node, &name, ctx).await?;
    Ok(name)
}

async fn folder_node(
    main: &MegaApi,
    folder: &MegaApi,
    account: bool,
    ctx: &TaskCtx,
    link: &str,
    sub: Option<&str>,
) -> Result<Node, TaskError> {
    if account {
        let auth = main.account_auth().map_err(|e| TaskError::failed("tg_mega.no_auth", e.to_string()))?;
        folder.set_account_auth(&auth).map_err(|e| session::error(&e))?;
    }
    wait(ctx, folder.login_to_folder(link)).await?;
    wait(ctx, folder.fetch_nodes()).await?;
    let root = folder.root().map_err(|e| TaskError::failed("tg_mega.no_root", e.to_string()))?;
    let Some(sub) = sub else { return Ok(root) };
    handle(sub)
        .and_then(|handle| folder.node(handle).ok())
        .ok_or_else(|| TaskError::failed("tg_mega.no_subfolder", "no node with the link's handle"))
}

async fn download(api: &MegaApi, node: &Node, name: &str, ctx: &TaskCtx) -> Result<(), TaskError> {
    let target = ctx.folder.join(name);
    for attempt in 0..retry::ATTEMPTS {
        let mut transfer = api.start_download(node.handle, &ctx.folder, Some(name)).map_err(|e| session::error(&e))?;
        let report = |seen: mega_rs::Progress| {
            if seen.total > 0 {
                ctx.progress.set_total(seen.total);
            }
            ctx.progress.set_done(seen.transferred);
            ctx.progress.set_speed(seen.speed);
        };
        let error = match follow(&mut transfer, ctx, report).await {
            Ok(_) => return Ok(()),
            Err(Error::Cancelled) => return Err(TaskError::Cancelled),
            Err(e @ Error::Api { code: -13, .. }) => e,
            Err(e) => return Err(session::error(&e)),
        };
        let expected = transfer.progress().total.max(size(node));
        drop(transfer);
        let path = target.clone();
        let local = tokio::task::spawn_blocking(move || retry::local_size(&path)).await.unwrap_or(0);
        tracing::warn!(local, expected, attempt, "MEGA download incomplete");
        if retry::complete_enough(expected, local) {
            return Ok(());
        }
        if attempt + 1 == retry::ATTEMPTS {
            return Err(session::error(&error));
        }
        let path = target.clone();
        let _ = tokio::task::spawn_blocking(move || {
            std::fs::remove_dir_all(&path).or_else(|_| std::fs::remove_file(&path))
        })
        .await;
        ctx.cancel.run_until_cancelled(tokio::time::sleep(retry::delay(attempt))).await.ok_or(TaskError::Cancelled)?;
    }
    Ok(())
}

fn size(node: &Node) -> u64 {
    u64::try_from(node.size).ok().filter(|size| *size < 1 << 62).unwrap_or(0)
}

fn handle(text: &str) -> Option<u64> {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    if text.len() != 8 {
        return None;
    }
    let bits =
        text.bytes().try_fold(0u64, |bits, c| ALPHABET.iter().position(|&a| a == c).map(|i| bits << 6 | i as u64))?;
    let [_, _, b0, b1, b2, b3, b4, b5] = bits.to_be_bytes();
    Some(u64::from_le_bytes([b0, b1, b2, b3, b4, b5, 0, 0]))
}

fn collect(folder: &Path, name: &str) -> io::Result<FileSet> {
    let top = folder.join(name);
    let paths = if std::fs::symlink_metadata(&top)?.is_dir() { files::walk(&top)? } else { vec![top] };
    let entries = paths.iter().filter_map(|path| {
        let size = std::fs::metadata(path).ok()?.len();
        Some(FileEntry::new(path.strip_prefix(folder).ok()?, size, FileKind::Other))
    });
    Ok(FileSet::from(entries.collect::<Vec<_>>()))
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_subfolder_handle_decodes_as_the_sdk_does() {
        assert_eq!(super::handle("GJ42Ga4C"), Some(0x02ae_1936_9e18));
        assert_eq!(super::handle("GJ42Ga4"), None);
        assert_eq!(super::handle("GJ42Ga4+"), None);
    }
}
