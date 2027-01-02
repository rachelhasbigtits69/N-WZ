//! One file through a Drive resumable session, resumed at Drive's reported offset, restarted on the next account after
//! quota errors. `file`: the loop, whose retries wait longer each time and count anew once more of the file arrived;
//! `start`, `put`, `status`, `read`: the protocol; `Meter`: progress that never goes backwards; `sniff`: MIME type.

use std::io::SeekFrom;
use std::path::Path;
use std::time::{Duration, Instant};

use rmlx_net::header::{CONTENT_RANGE, CONTENT_TYPE, HeaderValue, LOCATION, RANGE};
use rmlx_net::{Method, Request, Response, StatusCode, Url, chain};
use rmlx_tools::files;
use rmlx_types::Progress;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncSeekExt};

use crate::api::{Drive, DriveError, TIMEOUT};

const RETRIES: u32 = 10;
const HEAD: u64 = 8192;

pub(crate) struct Meter<'a> {
    progress: &'a Progress,
    start: Instant,
    counted: u64,
}

impl<'a> Meter<'a> {
    pub fn new(progress: &'a Progress) -> Self {
        Self { progress, start: Instant::now(), counted: 0 }
    }

    pub fn next_file(&mut self) {
        self.counted = 0;
    }

    fn reach(&mut self, bytes: u64) {
        if bytes > self.counted {
            self.progress.advance(bytes - self.counted);
            self.counted = bytes;
        }
        let secs = self.start.elapsed().as_secs_f64();
        if secs > 0.0 {
            #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, clippy::cast_precision_loss)]
            self.progress.set_speed((self.progress.snapshot().done as f64 / secs) as u64);
        }
    }
}

pub(crate) struct Meta<'a> {
    pub name: &'a str,
    pub parent: &'a str,
    pub description: &'a str,
}

enum Step {
    Session(Url),
    At(u64),
    Done(String),
}

fn local(error: impl ToString) -> DriveError {
    DriveError::local(error.to_string())
}

pub(crate) async fn file(
    drive: &mut Drive,
    folder: &Path,
    rel: &Path,
    meta: &Meta<'_>,
    chunk: u64,
    meter: &mut Meter<'_>,
) -> Result<(String, String), DriveError> {
    let mut file = tokio::fs::File::from_std(files::beneath(folder, rel).map_err(local)?);
    let size = file.metadata().await.map_err(local)?.len();
    let mime = sniff(&mut file).await?;
    let body = json!({
        "name": meta.name, "description": meta.description, "mimeType": mime, "parents": [meta.parent],
    })
    .to_string();
    if size == 0 {
        let url = drive.url("/drive/v3/files", &[("supportsAllDrives", "true")])?;
        let created = drive.call(|| with_json(Method::POST, url.clone(), &body)).await?;
        return Ok((id(&created)?, mime));
    }
    let (mut session, mut offset, mut ask, mut retries) = (None::<Url>, 0, false, 0);
    loop {
        let step = match &session {
            None => start(drive, &body, &mime, size).await,
            Some(url) if ask => status(drive, url, size).await,
            Some(url) => put(drive, url, &mut file, offset, size, chunk).await,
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
                return Ok((id, mime));
            }
            Err(error)
                if matches!(error.reason.as_str(), "userRateLimitExceeded" | "dailyLimitExceeded")
                    && drive.auth.rotate() =>
            {
                tracing::info!(reason = %error.reason, "trying again");
                (session, ask) = (None, false);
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

async fn sniff(file: &mut tokio::fs::File) -> Result<String, DriveError> {
    let mut head = Vec::new();
    (&mut *file).take(HEAD).read_to_end(&mut head).await.map_err(local)?;
    file.seek(SeekFrom::Start(0)).await.map_err(local)?;
    if let Some(kind) = infer::get(&head) {
        return Ok(kind.mime_type().to_owned());
    }
    let text = std::str::from_utf8(&head).map_or_else(|e| e.error_len().is_none(), |_| true);
    Ok(if text { "text/plain" } else { "application/octet-stream" }.to_owned())
}

pub(crate) fn with_json(method: Method, url: Url, body: &str) -> Request {
    let mut request = Request::new(method, url);
    request.headers_mut().insert(CONTENT_TYPE, HeaderValue::from_static("application/json; charset=UTF-8"));
    *request.body_mut() = Some(body.to_owned().into());
    request
}

fn id(value: &Value) -> Result<String, DriveError> {
    value["id"].as_str().map(str::to_owned).ok_or_else(|| local(format!("no id in {value}")))
}

async fn start(drive: &mut Drive, body: &str, mime: &str, size: u64) -> Result<Step, DriveError> {
    let url = drive.url("/upload/drive/v3/files", &[("uploadType", "resumable"), ("supportsAllDrives", "true")])?;
    let (mime, size) = (HeaderValue::from_str(mime).map_err(local)?, HeaderValue::from(size));
    let response = drive
        .send(|| {
            let mut request = with_json(Method::POST, url.clone(), body);
            request.headers_mut().insert("x-upload-content-type", mime.clone());
            request.headers_mut().insert("x-upload-content-length", size.clone());
            request
        })
        .await?;
    let location = response.headers().get(LOCATION).and_then(|v| v.to_str().ok()).unwrap_or_default();
    Url::parse(location).map(Step::Session).map_err(|_| local("Drive gave no upload session"))
}

async fn put(
    drive: &mut Drive,
    url: &Url,
    file: &mut tokio::fs::File,
    offset: u64,
    size: u64,
    chunk: u64,
) -> Result<Step, DriveError> {
    let len = chunk.min(size - offset);
    let mut bytes = Vec::new();
    file.seek(SeekFrom::Start(offset)).await.map_err(local)?;
    (&mut *file).take(len).read_to_end(&mut bytes).await.map_err(local)?;
    if bytes.len() as u64 != len {
        return Err(local("the file shrank while it was uploading"));
    }
    let range = HeaderValue::from_str(&format!("bytes {offset}-{}/{size}", offset + len - 1)).map_err(local)?;
    let mut template = Request::new(Method::PUT, url.clone());
    template.headers_mut().insert(CONTENT_RANGE, range);
    *template.body_mut() = Some(bytes.into());
    let response =
        drive.send(|| template.try_clone().unwrap_or_else(|| Request::new(Method::PUT, url.clone()))).await?;
    read(response).await
}

async fn status(drive: &mut Drive, url: &Url, size: u64) -> Result<Step, DriveError> {
    let range = HeaderValue::from_str(&format!("bytes */{size}")).map_err(local)?;
    let response = drive
        .send(|| {
            let mut request = Request::new(Method::PUT, url.clone());
            request.headers_mut().insert(CONTENT_RANGE, range.clone());
            *request.body_mut() = Some(Vec::new().into());
            request
        })
        .await?;
    read(response).await
}

async fn read(response: Response) -> Result<Step, DriveError> {
    if response.status() == StatusCode::PERMANENT_REDIRECT {
        let range = response.headers().get(RANGE).and_then(|v| v.to_str().ok()).unwrap_or_default();
        let held = range.rsplit_once('-').and_then(|(_, end)| end.parse::<u64>().ok()).map_or(0, |end| end + 1);
        return Ok(Step::At(held));
    }
    let text = match tokio::time::timeout(TIMEOUT, response.text()).await {
        Ok(Ok(text)) => text,
        Ok(Err(e)) => return Err(DriveError::network(chain(&e))),
        Err(_) => return Err(DriveError::network("Drive stalled mid-answer".into())),
    };
    id(&serde_json::from_str(&text).map_err(local)?).map(Step::Done)
}
