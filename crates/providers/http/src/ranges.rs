//! Splits a download into up to ten ranged connections writing at their offsets. `split`: the ranges; `Segment`:
//! `run`, `resume` (requires a matching 206), `pump`.

use std::io::SeekFrom;
use std::path::Path;

use rmlx_net::Response;
use rmlx_net::header::CONTENT_RANGE;
use rmlx_types::{Progress, TaskError};
use tokio::fs::OpenOptions;
use tokio::io::{AsyncSeekExt, AsyncWriteExt};

use crate::fetch::{Failure, Fetch, TIMEOUT, Tries, disk};
use rmlx_net::chain;

const MAX_CONNECTIONS: u64 = 10;

pub(crate) fn split(total: u64, min_split: u64) -> Vec<(u64, u64)> {
    let count = (total / min_split.max(1)).clamp(1, MAX_CONNECTIONS);
    let len = total.div_ceil(count);
    (0..count).map(|i| (i * len, ((i + 1) * len).min(total))).filter(|(start, end)| start < end).collect()
}

#[derive(Clone, Copy)]
pub(crate) struct Segment<'a> {
    pub fetch: &'a Fetch,
    pub path: &'a Path,
    pub progress: &'a Progress,
    pub start: u64,
    pub end: Option<u64>,
    pub ranged: bool,
}

impl Segment<'_> {
    pub async fn run(self, mut first: Option<Response>) -> Result<u64, TaskError> {
        let mut file = OpenOptions::new().write(true).open(self.path).await.map_err(|e| disk(&e))?;
        let (mut pos, mut high, mut tries) = (self.start, self.start, Tries::default());
        while self.end.is_none_or(|end| pos < end) {
            let response = match first.take() {
                Some(response) => response,
                None if self.ranged => self.resume(pos).await?,
                None => {
                    pos = self.start;
                    self.fetch.get(None).await?
                }
            };
            file.seek(SeekFrom::Start(pos)).await.map_err(|e| disk(&e))?;
            let before = high;
            let outcome = self.pump(response, &mut file, &mut pos, &mut high).await;
            if high > before {
                tries.reset();
            }
            match outcome {
                Ok(()) if self.end.is_none_or(|end| pos >= end) => break,
                Ok(()) => tries.wait(self.fetch, "the connection closed early".into()).await?,
                Err(Failure::Retry(why)) => tries.wait(self.fetch, why).await?,
                Err(Failure::Fatal(error)) => return Err(error),
            }
        }
        file.flush().await.map_err(|e| disk(&e))?;
        Ok(pos - self.start)
    }

    async fn resume(&self, pos: u64) -> Result<Response, TaskError> {
        let response = self.fetch.get(Some((pos, self.end))).await?;
        let starts_at = response
            .headers()
            .get(CONTENT_RANGE)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("bytes ")?.split('-').next()?.parse::<u64>().ok());
        if starts_at != Some(pos) {
            return Err(TaskError::failed("dl_http.no_ranges", "a range request didn't get its range"));
        }
        Ok(response)
    }

    async fn pump(
        &self,
        mut response: Response,
        file: &mut tokio::fs::File,
        pos: &mut u64,
        high: &mut u64,
    ) -> Result<(), Failure> {
        loop {
            let chunk = match tokio::time::timeout(TIMEOUT, response.chunk()).await {
                Err(_) => return Err(Failure::Retry("no data in 30 s".into())),
                Ok(Err(e)) => return Err(Failure::Retry(chain(&e.without_url()))),
                Ok(Ok(None)) => return Ok(()),
                Ok(Ok(Some(chunk))) => chunk,
            };
            let room = self.end.map_or(chunk.len(), |end| usize::try_from(end - *pos).unwrap_or(usize::MAX));
            let take = chunk.len().min(room);
            file.write_all(&chunk[..take]).await.map_err(|e| Failure::Fatal(disk(&e)))?;
            *pos += take as u64;
            if *pos > *high {
                self.progress.advance(*pos - *high);
                *high = *pos;
            }
            if take < chunk.len() || self.end == Some(*pos) {
                return Ok(());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::split;

    #[test]
    fn splits_like_aria2c() {
        const MIB: u64 = 1 << 20;
        assert_eq!(split(15 * MIB, 10 * MIB), [(0, 15 * MIB)]);
        assert_eq!(split(64 * MIB, 10 * MIB).len(), 6);
        assert_eq!(split(1000 * MIB, 10 * MIB).len(), 10);
        let parts = split(64 * MIB + 7, 10 * MIB);
        assert_eq!((parts[0].0, parts[parts.len() - 1].1), (0, 64 * MIB + 7));
        assert!(parts.windows(2).all(|w| w[0].1 == w[1].0));
    }
}
