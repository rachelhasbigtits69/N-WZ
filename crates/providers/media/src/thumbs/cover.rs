//! `cover`: copies an audio file's embedded cover out unchanged, as its thumbnail.

use std::path::{Path, PathBuf};

use rmlx_types::{TaskCtx, TaskError};

use super::{Thumbs, arg};

pub(super) async fn cover(thumbs: &Thumbs, file: &Path, ctx: &TaskCtx) -> Result<PathBuf, TaskError> {
    let out = thumbs.fresh(ctx, "jpg").await?;
    let args = vec!["-i".into(), arg(file)?, "-an".into(), "-vcodec".into(), "copy".into(), arg(&out)?];
    thumbs.run(args, ctx).await?;
    thumbs.made(out).await
}
