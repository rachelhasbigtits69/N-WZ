//! A downloader plugin as a `Downloader`. `PluginDownloader`: `accepts` asks about a link; `download` waits for the
//! task's slot, never seeds, and checks that there is output and that it is inside the task folder.

use std::sync::Arc;

use async_trait::async_trait;
use rmlx_plugin_api::host::downloader::DownloaderPre;
use rmlx_types::{Accept, DownloadJob, Downloaded, Downloader, EngineHint, Provider, Source, TaskCtx, TaskError};

use super::convert::{accept, answer, made, source};
use super::{blocking, for_task, name};
use crate::host::refused;
use crate::runtime::{Call, Plugin};

#[derive(Debug)]
pub struct PluginDownloader {
    plugin: Arc<Plugin>,
}

impl PluginDownloader {
    #[must_use]
    pub fn new(plugin: Arc<Plugin>) -> Self {
        Self { plugin }
    }
}

impl Provider for PluginDownloader {
    fn id(&self) -> &str {
        name(&self.plugin)
    }

    fn plugin(&self) -> bool {
        true
    }
}

#[async_trait]
impl Downloader for PluginDownloader {
    fn accepts(&self, link: &Source, _: &EngineHint) -> Accept {
        let Some(asked) = source(link) else { return Accept::No };
        accept(blocking(|| async {
            let call = self.plugin.call(Call::default(), |mut store, pre| async move {
                let plugin = DownloaderPre::new(pre)?.instantiate_async(&mut store).await?;
                plugin.call_accepts(&mut store, &asked).await
            });
            call.await.ok().flatten()
        }))
    }

    async fn download(&self, job: &DownloadJob, ctx: &TaskCtx) -> Result<Downloaded, TaskError> {
        job.start.wait(ctx).await?;
        let asked = source(&job.source).ok_or_else(|| refused("not a source a plugin takes"));
        let call = self.plugin.call(for_task(ctx), |mut store, pre| async move {
            let asked = asked?;
            let plugin = DownloaderPre::new(pre)?.instantiate_async(&mut store).await?;
            plugin.call_download(&mut store, &asked).await
        });
        let files = made(&ctx.folder, answer(call.await)?)?;
        if files.files.is_empty() {
            return Err(TaskError::failed("pipeline.resolve_empty", "the plugin made no file"));
        }
        Ok(files.into())
    }
}
