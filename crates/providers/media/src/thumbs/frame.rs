//! Takes a thumbnail frame from the middle of a video. `mid_frame`: probes the duration if unknown, else uses 3 s;
//! `args`: the ffmpeg arguments.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rmlx_types::{TaskCtx, TaskError};

use super::{Thumbs, arg};

pub(super) async fn mid_frame(
    thumbs: &Thumbs,
    file: &Path,
    duration: Option<Duration>,
    ctx: &TaskCtx,
) -> Result<PathBuf, TaskError> {
    let duration = match duration {
        Some(d) => Some(d),
        None => thumbs.prober.probe(file).await.ok().and_then(|info| info.duration),
    };
    let out = thumbs.fresh(ctx, "jpg").await?;
    thumbs.run(args(duration, arg(file)?, arg(&out)?), ctx).await?;
    thumbs.made(out).await
}

fn args(duration: Option<Duration>, file: OsString, out: OsString) -> Vec<OsString> {
    let at = duration.map_or(0, |d| d.as_secs());
    let at = if at == 0 { 3 } else { at } / 2;
    let head = ["-ss".into(), at.to_string().into(), "-i".into(), file];
    let tail = ["-vf", "thumbnail,format=yuv420p", "-q:v", "1", "-frames:v", "1"].map(OsString::from);
    head.into_iter().chain(tail).chain([out]).collect()
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::args;

    #[test]
    fn the_frame_is_from_the_middle_or_second_one() {
        let line = |d| args(d, "v".into(), "o".into()).join(" ".as_ref()).into_string().unwrap();
        assert_eq!(
            line(Some(Duration::from_secs(125))),
            "-ss 62 -i v -vf thumbnail,format=yuv420p -q:v 1 -frames:v 1 o"
        );
        assert!(line(None).starts_with("-ss 1 "));
    }
}
