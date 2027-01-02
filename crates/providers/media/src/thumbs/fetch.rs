//! Fetches `-t` links and TMDB posters through the guarded client and converts them, and any other image, to JPEG with
//! ffmpeg. `image`: one fetch per link per task; `download`: HEAD check, then a size-capped GET; `convert`: checks
//! limits before decoding.

use std::ffi::OsString;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::time::Duration;

use rmlx_net::{Method, Request, Response, StatusCode, Url, header};
use rmlx_types::{TaskCtx, TaskError};

use super::{Thumbs, arg, limit};

const TIMEOUT: Duration = Duration::from_secs(30);
const NOT_IMAGES: [&str; 6] =
    ["text/", "application/json", "application/xml", "application/javascript", "video/", "audio/"];

pub(super) async fn image(thumbs: &Thumbs, url: &str, ctx: &TaskCtx) -> Result<PathBuf, TaskError> {
    let mut hasher = DefaultHasher::new();
    url.hash(&mut hasher);
    let raw = thumbs.fresh(ctx, "img").await?;
    let out = raw.with_file_name(format!("link-{:016x}.jpg", hasher.finish()));
    let failed = out.with_extension("failed");
    if out.is_file() {
        return Ok(out);
    }
    if failed.exists() {
        return Err(super::failed(&"this link gave no thumbnail before"));
    }
    let fetched = async {
        let bytes = download(thumbs, url).await?;
        tokio::fs::write(&raw, bytes).await.map_err(|e| super::failed(&e))?;
        let converted = convert(thumbs, &raw, out, ctx).await;
        _ = tokio::fs::remove_file(&raw).await;
        converted
    };
    let fetched = ctx.cancel.run_until_cancelled(fetched).await.ok_or(TaskError::Cancelled)?;
    if matches!(fetched, Err(TaskError::Failed { .. })) {
        _ = tokio::fs::write(&failed, "").await;
    }
    fetched
}

pub(super) async fn convert(thumbs: &Thumbs, raw: &Path, out: PathBuf, ctx: &TaskCtx) -> Result<PathBuf, TaskError> {
    limit::check(thumbs.prober.as_ref(), raw).await?;
    let mut args = vec![OsString::from("-i"), arg(raw)?];
    args.extend(["-frames:v", "1", "-q:v", "2", "-f", "mjpeg"].map(OsString::from));
    args.push(arg(&out)?);
    thumbs.run(args, ctx).await?;
    thumbs.made(out).await
}

async fn download(thumbs: &Thumbs, url: &str) -> Result<Vec<u8>, TaskError> {
    let client = thumbs.http.as_ref().ok_or_else(|| super::failed(&"no HTTP client"))?;
    let url = Url::parse(url).map_err(|e| super::failed(&e))?;
    let work = async {
        if let Ok(head) = client.execute(Request::new(Method::HEAD, url.clone())).await {
            let kind = head.headers().get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or_default();
            if NOT_IMAGES.iter().any(|t| kind.starts_with(t)) {
                return Err(super::failed(&format!("not an image: {kind}")));
            }
        }
        let response = client.execute(Request::new(Method::GET, url)).await.map_err(|e| super::failed(&e))?;
        if response.status() != StatusCode::OK {
            return Err(super::failed(&format!("HTTP {}", response.status())));
        }
        read_capped(response, limit::MAX_BYTES).await
    };
    tokio::time::timeout(TIMEOUT, work).await.map_err(|_| super::failed(&"timed out"))?
}

pub(super) async fn read_capped(mut response: Response, cap: u64) -> Result<Vec<u8>, TaskError> {
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|e| super::failed(&e))? {
        body.extend_from_slice(&chunk);
        if body.len() as u64 > cap {
            return Err(TaskError::failed("media.image_too_large", format!("over {cap} bytes")));
        }
    }
    Ok(body)
}
