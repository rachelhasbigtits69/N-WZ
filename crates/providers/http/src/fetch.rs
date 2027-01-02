//! One GET with aria2c-like timeouts and retries; links and headers never reach messages. `Fetch::get`: retries
//! transient failures only; `Tries`: counter and wait; `status`, `network`, `disk`: error mapping.

use std::time::Duration;

use rmlx_net::header::{HeaderMap, HeaderValue, RANGE};
use rmlx_net::{Client, Method, Request, Response, StatusCode, Url, chain};
use rmlx_types::TaskError;

pub(crate) const TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug)]
pub(crate) enum Failure {
    Retry(String),
    Fatal(TaskError),
}

impl From<TaskError> for Failure {
    fn from(error: TaskError) -> Self {
        Self::Fatal(error)
    }
}

#[derive(Debug)]
pub(crate) struct Fetch {
    pub client: Client,
    pub url: Url,
    pub headers: HeaderMap,
    pub tries: u32,
    pub retry_wait: Duration,
}

impl Fetch {
    pub async fn get(&self, range: Option<(u64, Option<u64>)>) -> Result<Response, TaskError> {
        let mut tries = Tries::default();
        loop {
            match self.once(range).await {
                Ok(response) => return Ok(response),
                Err(Failure::Retry(why)) => tries.wait(self, why).await?,
                Err(Failure::Fatal(error)) => return Err(error),
            }
        }
    }

    async fn once(&self, range: Option<(u64, Option<u64>)>) -> Result<Response, Failure> {
        let mut request = Request::new(Method::GET, self.url.clone());
        *request.headers_mut() = self.headers.clone();
        if let Some((start, end)) = range {
            let value = match end {
                Some(end) => format!("bytes={start}-{}", end.saturating_sub(1)),
                None => format!("bytes={start}-"),
            };
            request.headers_mut().insert(RANGE, HeaderValue::from_str(&value).map_err(|e| network(&e))?);
        }
        let response = match tokio::time::timeout(TIMEOUT, self.client.execute(request)).await {
            Err(_) => return Err(Failure::Retry("no answer in 30 s".into())),
            Ok(Err(rmlx_net::Error::Refused(refused))) => {
                let reason = refused.to_string();
                return Err(Failure::Fatal(TaskError::with_args(
                    "dl_http.refused",
                    &[("reason", &reason)],
                    reason.clone(),
                )));
            }
            Ok(Err(rmlx_net::Error::Url(e))) => {
                return Err(Failure::Fatal(TaskError::failed("dl_http.bad_link", e.to_string())));
            }
            Ok(Err(rmlx_net::Error::Http(e))) => return Err(Failure::Retry(chain(&e))),
            Ok(Ok(response)) => response,
        };
        status(response.status())?;
        Ok(response)
    }
}

fn status(code: StatusCode) -> Result<(), Failure> {
    let status = code.as_u16().to_string();
    let detail = format!("the server answered {code}");
    match code {
        _ if code.is_success() => Ok(()),
        _ if code.is_server_error() || code == StatusCode::REQUEST_TIMEOUT || code == StatusCode::TOO_MANY_REQUESTS => {
            Err(Failure::Retry(detail))
        }
        StatusCode::NOT_FOUND => Err(TaskError::failed("dl_http.not_found", detail).into()),
        StatusCode::UNAUTHORIZED => Err(TaskError::failed("dl_http.auth_failed", detail).into()),
        _ => Err(TaskError::with_args("dl_http.status", &[("status", &status)], detail).into()),
    }
}

#[derive(Debug, Default)]
pub(crate) struct Tries(u32);

impl Tries {
    pub fn reset(&mut self) {
        self.0 = 0;
    }

    pub async fn wait(&mut self, fetch: &Fetch, why: String) -> Result<(), TaskError> {
        self.0 += 1;
        if self.0 >= fetch.tries {
            return Err(TaskError::with_args("dl_http.network", &[("error", &why)], why.clone()));
        }
        tracing::debug!(try_ = self.0, %why, "retrying");
        tokio::time::sleep(fetch.retry_wait).await;
        Ok(())
    }
}

pub(crate) fn network(error: &(dyn std::error::Error + 'static)) -> Failure {
    Failure::Retry(chain(error))
}

pub(crate) fn disk(error: &std::io::Error) -> TaskError {
    TaskError::with_args("dl_http.write", &[("error", &error.to_string())], error.to_string())
}
