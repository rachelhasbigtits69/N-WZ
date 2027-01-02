//! The user's YouTube credentials from their own token pickle, never the bot's; the copy is deleted at once.
//! `Auth::load`, `bearer`: token, always refreshed with YouTube's scopes (the saved one may be Drive's); `forget`:
//! drops it; `failure`: error text.

use std::time::{Duration, Instant};

use rmlx_net::Client;
use rmlx_net::google::{self, Access, OAuth, TokenError};
use rmlx_types::{FileScope, Secret, StoredFile, TaskCtx, TaskError, UserId};

pub(crate) const SCOPES: [&str; 2] =
    ["https://www.googleapis.com/auth/youtube.upload", "https://www.googleapis.com/auth/youtube"];

const EARLY: Duration = Duration::from_secs(60);

pub(crate) struct Auth {
    oauth: OAuth,
    access: Option<Access>,
}

impl Auth {
    pub async fn load(ctx: &TaskCtx, owner: UserId) -> Result<Self, TaskError> {
        let file = format!("tokens/{}.pickle", owner.0);
        let Some(path) = ctx.files.copy_in(StoredFile::TokenPickle, FileScope::Own).await? else {
            return Err(TaskError::with_args("ul_youtube.no_token", &[("path", &file)], format!("{file} not found")));
        };
        let bytes = tokio::fs::read(&path).await;
        let _ = tokio::fs::remove_file(&path).await;
        let bytes = bytes.map_err(|e| TaskError::failed("core.unavailable", e.to_string()))?;
        Ok(Self { oauth: google::read(&bytes, &file)?, access: None })
    }

    pub async fn bearer(&mut self, http: &Client) -> Result<Secret, TaskError> {
        if let Some(access) = self.access.as_ref().filter(|a| a.until > Instant::now() + EARLY) {
            return Ok(access.token.clone());
        }
        let access = google::refresh(http, &self.oauth, &SCOPES).await.map_err(failure)?;
        let token = access.token.clone();
        self.access = Some(access);
        Ok(token)
    }

    pub fn forget(&mut self) {
        self.access = None;
    }
}

fn failure(error: TokenError) -> TaskError {
    let text = match &error {
        TokenError::Status { reason, detail, .. } if !reason.is_empty() => format!("{reason}: {detail}"),
        other => other.to_string(),
    };
    TaskError::with_args("ul_youtube.auth_failed", &[("error", &text)], error.to_string())
}
