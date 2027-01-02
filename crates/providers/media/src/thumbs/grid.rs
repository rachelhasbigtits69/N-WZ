//! Tiles screenshots into one thumbnail (`-tl`, `THUMBNAIL_LAYOUT`). `grid`: shoots into a numbered-file folder and
//! tiles it, always removing the folder.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use rmlx_types::{TaskCtx, TaskError};

use super::{Thumbs, arg, screenshots};

pub(super) async fn grid(
    thumbs: &Thumbs,
    file: &Path,
    cols: u32,
    rows: u32,
    ctx: &TaskCtx,
) -> Result<PathBuf, TaskError> {
    let dir = thumbs.fresh(ctx, "grid").await?;
    let made = async {
        let count = cols.checked_mul(rows).ok_or_else(|| super::failed(&"the grid is too large"))?;
        let shots = screenshots::take(thumbs, file, count, &dir, |i| format!("{i:02}.png"), ctx).await?;
        if shots.is_empty() {
            return Err(TaskError::failed("media.thumbnail_failed", "no duration for the grid's screenshots"));
        }
        let out = thumbs.fresh(ctx, "jpg").await?;
        let dir = std::path::absolute(&dir).map_err(|e| super::failed(&e))?;
        let pattern = format!("{}{}%02d.png", dir.to_string_lossy().replace('%', "%%"), std::path::MAIN_SEPARATOR);
        thumbs.run(args(cols, rows, pattern.into(), arg(&out)?), ctx).await?;
        thumbs.made(out).await
    }
    .await;
    _ = tokio::fs::remove_dir_all(&dir).await;
    made
}

fn args(cols: u32, rows: u32, pattern: OsString, out: OsString) -> Vec<OsString> {
    let filter = format!("tile={cols}x{rows},thumbnail,format=yuv420p");
    let mut args: Vec<OsString> = vec!["-i".into(), pattern, "-vf".into(), filter.into()];
    args.extend(["-q:v", "1", "-frames:v", "1", "-f", "mjpeg"].map(OsString::from));
    args.push(out);
    args
}

#[cfg(test)]
mod tests {
    use rmlx_types::thumbnail_layout as layout;

    use super::args;

    #[test]
    fn layouts_are_normalized_as_wzmlx_does() {
        assert_eq!(layout("3-4"), Some((3, 4)));
        assert_eq!(layout("2x2"), Some((2, 2)));
        assert_eq!(layout("3 by 4"), Some((3, 4)));
        for bad in ["x", "3", "0x4", "3-4-5", "", "70000x70000", "99x99", "3x"] {
            assert_eq!(layout(bad), None, "{bad}");
        }
        let line = args(3, 4, "d/%02d.png".into(), "o.jpg".into()).join(" ".as_ref()).into_string().unwrap();
        assert_eq!(line, "-i d/%02d.png -vf tile=3x4,thumbnail,format=yuv420p -q:v 1 -frames:v 1 -f mjpeg o.jpg");
    }
}
