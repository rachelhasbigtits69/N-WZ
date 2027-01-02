//! Downloads through the guarded client, capped while streaming; errors name no URL, which may hold credentials.
//! `small`: into memory; `to_file`: to disk with its sha256; `open`: the request.

use std::path::Path;

use rmlx_net::{Client, Method, Request, Response, Url};
use rmlx_types::UpdateError;
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;
use tracing::warn;

const SMALL_CAP: u64 = 64 << 10;

async fn open(client: &Client, url: Url, cap: u64) -> Result<Response, UpdateError> {
    let response = client.execute(Request::new(Method::GET, url)).await.map_err(|e| {
        warn!(error = %e, "update download");
        UpdateError::Fetch
    })?;
    if !response.status().is_success() || response.content_length().is_some_and(|n| n > cap) {
        warn!(status = %response.status(), "update download");
        return Err(UpdateError::Fetch);
    }
    Ok(response)
}

pub(super) async fn small(client: &Client, url: Url) -> Result<Vec<u8>, UpdateError> {
    let mut response = open(client, url, SMALL_CAP).await?;
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| UpdateError::Fetch)? {
        body.extend_from_slice(&chunk);
        if body.len() as u64 > SMALL_CAP {
            return Err(UpdateError::Fetch);
        }
    }
    Ok(body)
}

pub(super) async fn to_file(client: &Client, url: Url, path: &Path, cap: u64) -> Result<String, UpdateError> {
    let written = async {
        let mut response = open(client, url, cap).await?;
        let mut file = tokio::fs::File::create(path).await.map_err(|_| UpdateError::Fetch)?;
        let (mut hash, mut got) = (Sha256::new(), 0u64);
        while let Some(chunk) = response.chunk().await.map_err(|_| UpdateError::Fetch)? {
            got += chunk.len() as u64;
            if got > cap {
                return Err(UpdateError::Fetch);
            }
            hash.update(&chunk);
            file.write_all(&chunk).await.map_err(|_| UpdateError::Fetch)?;
        }
        file.flush().await.map_err(|_| UpdateError::Fetch)?;
        Ok(hash.finalize().iter().map(|b| format!("{b:02x}")).collect())
    }
    .await;
    if written.is_err() {
        let _ = tokio::fs::remove_file(path).await;
    }
    written
}
