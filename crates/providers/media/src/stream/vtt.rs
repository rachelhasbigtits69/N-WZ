//! Converts a subtitle track to WebVTT with ffmpeg fed from a pipe. `run`: streams the lines, at most track 31;
//! dropping the stream kills ffmpeg through `Kill`.

use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::Arc;

use futures_util::StreamExt as _;
use futures_util::stream::{BoxStream, unfold};
use rmlx_types::{ByteStream, Settings, StreamError};
use tokio::sync::mpsc;
use tokio::task::AbortHandle;

use crate::ffmpeg::Ffmpeg;

const MAX_INDEX: u32 = 31;

struct Kill(AbortHandle);

impl Drop for Kill {
    fn drop(&mut self) {
        self.0.abort();
    }
}

pub(super) async fn run(
    ffmpeg: Ffmpeg,
    input: ByteStream,
    index: u32,
    dir: PathBuf,
    settings: Arc<dyn Settings>,
) -> Result<BoxStream<'static, Result<String, StreamError>>, StreamError> {
    if index > MAX_INDEX {
        return Err(StreamError::Failed("bad track".into()));
    }
    tokio::fs::create_dir_all(&dir).await.map_err(|e| StreamError::Failed(e.to_string()))?;
    let mut args: Vec<OsString> = ["-i", "pipe:0", "-vn", "-an", "-map"].map(OsString::from).into();
    args.push(format!("0:s:{index}").into());
    args.extend(["-f", "webvtt", "-flush_packets", "1", "pipe:1"].map(OsString::from));
    let (tx, rx) = mpsc::unbounded_channel::<Result<String, StreamError>>();
    let lines = tx.clone();
    let convert = tokio::spawn(async move {
        let run = ffmpeg
            .piped(args, input, &dir, &*settings, |line| {
                _ = lines.send(Ok(line.to_owned()));
            })
            .await;
        if let Err(e) = run {
            _ = tx.send(Err(StreamError::Failed(e.to_string())));
        }
    });
    Ok(unfold((Kill(convert.abort_handle()), rx), |(kill, mut rx)| async move {
        let item = rx.recv().await;
        item.map(|item| (item, (kill, rx)))
    })
    .boxed())
}
