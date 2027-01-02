//! Files crossing a plugin's boundary. `read`: only inside `data/plugins/`, no link following, size capped;
//! `attachment`: downloads the replied media, whole or head only, into a folder the caller removes.

use std::io::Read;
use std::path::{Path, PathBuf};

use rmlx_types::{Attachment, AttachmentLimits};

use super::PluginError;
use crate::client::transport::Message;
use crate::dispatch::handler::Ctx;

const MAX: u64 = 50 << 20;

pub(super) async fn read(ctx: &Ctx, path: &Path) -> Result<(String, Vec<u8>), PluginError> {
    let root = std::path::absolute(ctx.data.join("plugins"))?;
    let path = path.to_owned();
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let read = tokio::task::spawn_blocking(move || {
        let file = rmlx_tools::files::beneath(&root, &path).map_err(|e| PluginError::Refused(e.to_string()))?;
        let mut data = Vec::new();
        file.take(MAX + 1).read_to_end(&mut data)?;
        if data.len() as u64 > MAX {
            return Err(PluginError::Refused(format!("{} is over 50 MiB", path.display())));
        }
        Ok(data)
    });
    Ok((name, read.await.map_err(std::io::Error::other)??))
}

pub(super) async fn attachment(
    ctx: &Ctx,
    message: &Message,
    limits: AttachmentLimits,
) -> Result<Option<(PathBuf, Attachment)>, PluginError> {
    let Some(reply) = message.reply.as_deref() else { return Ok(None) };
    let Some(file) = &reply.file else { return Ok(None) };
    let bytes = if file.size <= limits.whole_up_to { file.size } else { limits.head };
    let data = ctx.transport.download_head(reply.at, bytes).await?;
    let mut suffix = [0; 8];
    getrandom::fill(&mut suffix).map_err(std::io::Error::other)?;
    let suffix: String = suffix.iter().map(|b| format!("{b:02x}")).collect();
    let folder = ctx.data.join("tmp").join(format!("plugin-{suffix}"));
    let name = rmlx_tools::files::name(file.name.as_deref().unwrap_or("file"));
    tokio::fs::create_dir_all(&folder).await?;
    let path = folder.join(&name);
    tokio::fs::write(&path, data).await?;
    Ok(Some((folder, Attachment { path, name, size: file.size })))
}
