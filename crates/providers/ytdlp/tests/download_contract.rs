//! Tests of the real `yt-dlp` and `ffmpeg` on a locally served clip: flags, stdin options, names, progress and cancel.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use rmlx_provider_ytdlp::YtDlp;
use rmlx_testkit::Env;
use rmlx_tools::process::{self, Run};
use rmlx_tools::{Registry, Roots};
use rmlx_types::{DownloadJob, Downloader, EngineHint, OptionValue, Secret, Settings, Source, TaskError};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

struct NoSettings;

impl Settings for NoSettings {
    fn get(&self, _: &str) -> Option<OptionValue> {
        None
    }
}

fn tool(var: &str, name: &str) -> PathBuf {
    let found = || Registry::discover(Roots::system(BTreeMap::new())).ok()?.find(name);
    std::env::var_os(var).map(PathBuf::from).or_else(found).unwrap_or_else(|| name.into())
}

async fn serve(body: Vec<u8>) -> std::io::Result<String> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}/clip.mp4", listener.local_addr()?);
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let mut request = [0u8; 4096];
            let _ = stream.read(&mut request).await;
            let head = format!(
                "HTTP/1.1 200 OK
Content-Type: video/mp4
Content-Length: {}

",
                body.len()
            );
            let _ = stream.write_all(head.as_bytes()).await;
            if !request.starts_with(b"HEAD") {
                let _ = stream.write_all(&body).await;
            }
        }
    });
    Ok(url)
}

#[expect(clippy::unwrap_used, reason = "fails the test as a #[test] would")]
async fn clip(env: &Env) -> String {
    let dir = env.folder().join("..");
    let args = ["-v", "error", "-f", "lavfi", "-i", "testsrc=duration=1:size=64x64:rate=5", "-y", "clip.mp4"];
    let make = Run { args: args.iter().map(Into::into).collect(), ..Run::new(tool("FFMPEG", "ffmpeg"), &dir) };
    assert!(process::run(make, |_| {}).await.unwrap().status.success());
    serve(std::fs::read(dir.join("clip.mp4")).unwrap()).await.unwrap()
}

fn job(url: String) -> DownloadJob {
    let mut job = DownloadJob::owner(Source::Url(Secret::new(url)));
    job.hint = EngineHint::Named("ytdlp".into());
    job.opts.ytdlp_options = Some("{'format': 'best'}".into());
    job
}

fn ytdlp() -> YtDlp {
    YtDlp::new(tool("YTDLP", "yt-dlp"), Some(tool("FFMPEG", "ffmpeg")), Arc::new(NoSettings))
}

#[tokio::test]
#[ignore = "needs the real yt-dlp (YTDLP or PATH) and ffmpeg (FFMPEG)"]
async fn the_real_program_downloads_a_clip() {
    let env = Env::start().await.unwrap();
    let job = job(clip(&env).await);
    let ctx = env.ctx();
    let done = ytdlp().download(&job, &ctx).await.unwrap();
    assert_eq!(done.files.files.len(), 1, "{:?}", done.files);
    assert_eq!(done.files.name().as_deref(), Some("clip.mp4"));
    assert_eq!(ctx.progress.snapshot().done, done.files.total_size());
}

#[tokio::test]
#[ignore = "needs the real yt-dlp (YTDLP or PATH) and ffmpeg (FFMPEG)"]
async fn a_name_with_dollars_and_a_tilde_is_written_as_given() {
    let env = Env::start().await.unwrap();
    let mut job = job(clip(&env).await);
    job.opts.name = Some("~$HOME ${PATH} 50%".into());
    let done = ytdlp().download(&job, &env.ctx()).await.unwrap();
    let name = "~$HOME ${PATH} 50%.mp4";
    assert_eq!(done.files.files.len(), 1, "{:?}", done.files);
    assert_eq!(done.files.name().as_deref(), Some(name));
    assert!(env.folder().join(name).is_file());
}

#[tokio::test]
#[ignore = "needs the real yt-dlp (YTDLP or PATH) and ffmpeg (FFMPEG)"]
async fn a_title_in_any_script_names_the_file() {
    let env = Env::start().await.unwrap();
    let url = clip(&env).await.replace("clip.mp4", "%E6%97%A5%E6%9C%AC%20Caf%C3%A9.mp4");
    let done = ytdlp().download(&job(url), &env.ctx()).await.unwrap();
    assert_eq!(done.files.name().as_deref(), Some("日本 Café.mp4"));
}

#[tokio::test]
#[ignore = "needs the real yt-dlp (YTDLP or PATH) and ffmpeg (FFMPEG)"]
async fn the_real_program_stops_at_the_cancel() {
    let env = Env::start().await.unwrap();
    let job = job(env.server.url("/slow/10000000"));
    let ctx = env.ctx();
    let ytdlp = ytdlp();
    let cancel = async {
        while ctx.progress.snapshot().done == 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        ctx.cancel.cancel();
    };
    let run = async { tokio::join!(ctx.cancel.run_until_cancelled(ytdlp.download(&job, &ctx)), cancel) };
    let (out, ()) = tokio::time::timeout(Duration::from_secs(60), run).await.unwrap();
    assert!(matches!(out, None | Some(Err(TaskError::Cancelled))), "{out:?}");
    let closed = async {
        while env.server.stalled() > 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(2), closed).await.expect("yt-dlp still holds its connection");
}
