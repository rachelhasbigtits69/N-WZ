//! The MEGA downloader. `download`: runs a task for a MEGA link; `not_mega`: refuses other links before the SDK sees
//! them; `engine`: sets the SDK version as the engine label.

use std::sync::Arc;

use async_trait::async_trait;
use rmlx_tools::Host;
use rmlx_types::{Accept, DownloadJob, Downloaded, Downloader, EngineHint, Provider, Source, TaskCtx, TaskError};

use crate::session::Session;

mod active;
mod fetch;
pub(crate) mod link;
mod retry;

pub(crate) fn downloader(_host: &Host) -> Arc<dyn Downloader> {
    Arc::new(Mega::default())
}

#[derive(Debug, Default)]
struct Mega {
    active: active::Active,
}

impl Provider for Mega {
    fn id(&self) -> &str {
        "mega"
    }
}

#[async_trait]
impl Downloader for Mega {
    fn accepts(&self, source: &Source, _: &EngineHint) -> Accept {
        if matches!(source, Source::MegaLink(_)) { Accept::Yes(1) } else { Accept::No }
    }

    async fn download(&self, job: &DownloadJob, ctx: &TaskCtx) -> Result<Downloaded, TaskError> {
        let Source::MegaLink(link) = &job.source else {
            return Err(TaskError::failed("registry.none_accepts", "not a MEGA link"));
        };
        let link = link.expose();
        let kind = link::kind(link).ok_or_else(not_mega)?;
        let _held = self.active.reserve(link)?;
        let files = fetch::fetch(job, ctx, link, kind).await;
        ctx.progress.set_speed(0);
        Ok(Downloaded::from(files?))
    }
}

pub(crate) fn not_mega() -> TaskError {
    TaskError::failed("tg_mega.unresolved", "not a mega.nz link")
}

pub(crate) fn engine(session: &Session, ctx: &TaskCtx) -> Result<(), TaskError> {
    let version = session.api()?.version();
    ctx.progress.update_detail(|d| d.engine = format!("MegaSDK v{}", version.trim_start_matches('v')));
    Ok(())
}

#[cfg(test)]
mod tests {
    use rmlx_testkit::Env;
    use rmlx_types::{DownloadJob, Secret, Source, TaskError};

    use super::{Downloader, Mega};

    #[tokio::test]
    async fn a_mega_task_on_a_build_without_the_sdk_fails_with_the_message() {
        if mega_rs::BUILT {
            return;
        }
        let env = Env::start().await.unwrap();
        let ctx = env.ctx();
        let job = DownloadJob::owner(Source::MegaLink(Secret::new("https://mega.nz/file/abc#key")));
        let err = Mega::default().download(&job, &ctx).await.unwrap_err();
        assert!(matches!(&err, TaskError::Failed { key, .. } if key == "tg_mega.not_built"), "{err:?}");
        assert!(!env.folder().join(".mega_sdk").exists());
        let elsewhere = DownloadJob::owner(Source::MegaLink(Secret::new("https://mega.nz.evil.com/file/abc#key")));
        let err = Mega::default().download(&elsewhere, &ctx).await.unwrap_err();
        assert!(matches!(&err, TaskError::Failed { key, .. } if key == "tg_mega.unresolved"), "{err:?}");
    }
}

#[cfg(test)]
mod network;
