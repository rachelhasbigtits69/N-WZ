//! One `MegaApi` session with its SDK cache under the task's `.mega_sdk/`. `Session::open`: clears leftovers and
//! creates it; `close` and `drop`: join the SDK threads before deleting the cache, off the async runtime; `error`,
//! `failed`, `internal`, `not_built`: user-facing errors.

use std::path::{Path, PathBuf};

use mega_rs::{Error, MegaApi};
use rmlx_types::TaskError;

mod calls;
mod errors;

pub(crate) use calls::{account, end, follow, wait, wait_as};
pub(crate) use errors::text as words;

const USER_AGENT: &str = "WZML-X";

pub(crate) struct Session {
    api: Option<MegaApi>,
    cache: PathBuf,
}

impl Session {
    pub(crate) async fn open(folder: &Path, name: &str) -> Result<Self, TaskError> {
        if !mega_rs::BUILT {
            return Err(not_built());
        }
        let cache = folder.join(".mega_sdk").join(name);
        let _ = tokio::fs::remove_dir_all(&cache).await;
        tokio::fs::create_dir_all(&cache).await.map_err(|e| internal(&e))?;
        match MegaApi::new("", &cache, USER_AGENT) {
            Ok(api) => {
                rmlx_tools::versions::note(rmlx_tools::versions::MEGA, &api.version());
                Ok(Self { api: Some(api), cache })
            }
            Err(e) => {
                remove(None, &cache);
                Err(error(&e))
            }
        }
    }

    pub(crate) fn api(&self) -> Result<&MegaApi, TaskError> {
        self.api.as_ref().ok_or_else(|| internal(&"the session is closed"))
    }

    pub(crate) async fn close(mut self) {
        let (api, cache) = (self.api.take(), std::mem::take(&mut self.cache));
        let _ = tokio::task::spawn_blocking(move || remove(api, &cache)).await;
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let Some(api) = self.api.take() else { return };
        let cache = std::mem::take(&mut self.cache);
        match tokio::runtime::Handle::try_current() {
            Ok(runtime) => drop(runtime.spawn_blocking(move || remove(Some(api), &cache))),
            Err(_) => remove(Some(api), &cache),
        }
    }
}

fn remove(api: Option<MegaApi>, cache: &Path) {
    {
        let _api = api;
    }
    let _ = std::fs::remove_dir_all(cache);
    if let Some(parent) = cache.parent() {
        let _ = std::fs::remove_dir(parent);
    }
}

pub(crate) fn not_built() -> TaskError {
    TaskError::failed("tg_mega.not_built", "built without the MEGA SDK")
}

pub(crate) fn internal(e: &dyn std::fmt::Display) -> TaskError {
    let e = e.to_string();
    TaskError::with_args("tg_mega.internal", &[("error", &e)], e.clone())
}

pub(crate) fn error(e: &Error) -> TaskError {
    failed("tg_mega.error", e)
}

pub(crate) fn failed(key: &str, e: &Error) -> TaskError {
    match e {
        Error::NotBuilt => not_built(),
        Error::Cancelled => TaskError::Cancelled,
        e => {
            let text = errors::text(e);
            TaskError::with_args(key, &[("error", &text)], e.to_string())
        }
    }
}

#[cfg(test)]
mod tests {
    #[tokio::test]
    async fn the_version_noted_at_start_is_the_sdks_own() {
        if !mega_rs::BUILT {
            return;
        }
        let dir = std::env::temp_dir().join(format!("rmlx-mega-version-{}", std::process::id()));
        let session = super::Session::open(&dir, "version").await.unwrap();
        let version = session.api().unwrap().version();
        session.close().await;
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(version.trim_start_matches('v'), crate::SDK);
    }
}
