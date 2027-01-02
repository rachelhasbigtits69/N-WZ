//! One video through a resumable upload session in 4 MiB pieces. `video`: uploads a file, its retries waiting longer
//! each time and counting anew once more of it arrived; `with_retries`: restarts the whole file on transient failures;
//! `start`, `put`, `held`: open, send, ask what YouTube holds; `read`: parses answers.

use std::io::SeekFrom;
use std::path::Path;
use std::time::Duration;

use rmlx_net::header::{CONTENT_RANGE, CONTENT_TYPE, HeaderValue, LOCATION, RANGE};
use rmlx_net::{Method, Request, Response, StatusCode, Url};
use rmlx_tools::files;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncSeekExt};

use super::api::{Api, YtError};
use super::meter::Meter;

const CHUNK: u64 = 4 << 20;
const RETRIES: u32 = 5;

pub(crate) struct Meta<'a> {
    pub title: &'a str,
    pub description: &'a str,
    pub tags: &'a [String],
    pub category: &'a str,
    pub privacy: &'a str,
}

enum Step {
    Session(Url),
    At(u64),
    Done(String),
}

fn local(error: impl ToString) -> YtError {
    YtError::local(error.to_string())
}

pub(crate) async fn video(
    api: &mut Api,
    path: &Path,
    folder: &Path,
    meta: &Meta<'_>,
    meter: &mut Meter<'_>,
) -> Result<String, YtError> {
    let mut file = tokio::fs::File::from_std(files::beneath(folder, path).map_err(local)?);
    let size = file.metadata().await.map_err(local)?.len();
    if size == 0 {
        return Err(local("empty file"));
    }
    let body = json!({
        "snippet": {
            "title": meta.title, "description": meta.description, "tags": meta.tags, "categoryId": meta.category,
        },
        "status": {"privacyStatus": meta.privacy, "selfDeclaredMadeForKids": false},
    })
    .to_string();
    let (mut session, mut offset, mut ask, mut retries) = (None::<Url>, 0, false, 0);
    loop {
        let step = match &session {
            None => start(api, &body, size).await,
            Some(url) if ask => held(api, url, size).await,
            Some(url) => put(api, url, &mut file, offset, size).await,
        };
        match step {
            Ok(Step::Session(url)) => (session, offset) = (Some(url), 0),
            Ok(Step::At(at)) => {
                (offset, ask) = (at, false);
                if at > meter.counted {
                    retries = 0;
                }
                meter.reach(at);
            }
            Ok(Step::Done(id)) => {
                meter.reach(size);
                return Ok(id);
            }
            Err(error) if error.transient() && retries < RETRIES => {
                retries += 1;
                ask = session.is_some();
                tracing::warn!(%error, retries, "trying again");
                tokio::time::sleep(Duration::from_secs(u64::from(retries - 1))).await;
            }
            Err(error) => return Err(error),
        }
    }
}

pub(crate) async fn with_retries(
    api: &mut Api,
    path: &Path,
    folder: &Path,
    meta: &Meta<'_>,
    meter: &mut Meter<'_>,
    wait: Duration,
) -> Result<String, YtError> {
    let mut waits = [wait, wait * 4 / 3].into_iter();
    loop {
        match video(api, path, folder, meta, meter).await {
            Ok(id) => return Ok(id),
            Err(error) => match waits.next() {
                Some(wait) if error.transient() => tokio::time::sleep(wait).await,
                _ => return Err(error),
            },
        }
    }
}

async fn start(api: &mut Api, body: &str, size: u64) -> Result<Step, YtError> {
    let url = api.url("/upload/youtube/v3/videos", &[("uploadType", "resumable"), ("part", "snippet,status")])?;
    let length = HeaderValue::from(size);
    let response = api
        .send(|| {
            let mut request = Request::new(Method::POST, url.clone());
            request.headers_mut().insert(CONTENT_TYPE, HeaderValue::from_static("application/json; charset=UTF-8"));
            *request.body_mut() = Some(body.to_owned().into());
            request.headers_mut().insert("x-upload-content-type", HeaderValue::from_static("application/octet-stream"));
            request.headers_mut().insert("x-upload-content-length", length.clone());
            request
        })
        .await?;
    let location = response.headers().get(LOCATION).and_then(|v| v.to_str().ok()).unwrap_or_default();
    Url::parse(location).map(Step::Session).map_err(|_| local("YouTube gave no upload session"))
}

async fn put(api: &mut Api, url: &Url, file: &mut tokio::fs::File, offset: u64, size: u64) -> Result<Step, YtError> {
    let len = CHUNK.min(size - offset);
    let mut bytes = Vec::new();
    file.seek(SeekFrom::Start(offset)).await.map_err(local)?;
    (&mut *file).take(len).read_to_end(&mut bytes).await.map_err(local)?;
    if bytes.len() as u64 != len {
        return Err(local("the file shrank while it was uploading"));
    }
    let range = HeaderValue::from_str(&format!("bytes {offset}-{}/{size}", offset + len - 1)).map_err(local)?;
    let build = move || {
        let mut request = Request::new(Method::PUT, url.clone());
        request.headers_mut().insert(CONTENT_RANGE, range.clone());
        *request.body_mut() = Some(bytes.clone().into());
        request
    };
    let response = api.send(build).await?;
    read(api, response).await
}

async fn held(api: &mut Api, url: &Url, size: u64) -> Result<Step, YtError> {
    let range = HeaderValue::from_str(&format!("bytes */{size}")).map_err(local)?;
    let response = api
        .send(|| {
            let mut request = Request::new(Method::PUT, url.clone());
            request.headers_mut().insert(CONTENT_RANGE, range.clone());
            *request.body_mut() = Some(Vec::new().into());
            request
        })
        .await?;
    read(api, response).await
}

async fn read(api: &Api, response: Response) -> Result<Step, YtError> {
    if response.status() == StatusCode::PERMANENT_REDIRECT {
        let range = response.headers().get(RANGE).and_then(|v| v.to_str().ok()).unwrap_or_default();
        let held = range.rsplit_once('-').and_then(|(_, end)| end.parse::<u64>().ok()).map_or(0, |end| end + 1);
        return Ok(Step::At(held));
    }
    id(&api.json(response).await?).map(Step::Done)
}

fn id(value: &Value) -> Result<String, YtError> {
    value["id"].as_str().map(str::to_owned).ok_or_else(|| local(format!("no id in {value}")))
}
