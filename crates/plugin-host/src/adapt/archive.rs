//! Extractor and compressor plugins as core traits: task files go in as read-only handles, and what comes back is
//! checked to be inside the task folder. `PluginExtractor`: `handles` sees only name and size, `extract`;
//! `PluginCompressor`: lists formats once, `compress`.

use std::sync::Arc;

use async_trait::async_trait;
use rmlx_plugin_api::host::compressor::CompressorPre;
use rmlx_plugin_api::host::extractor::ExtractorPre;
use rmlx_plugin_api::host::types as wit;
use rmlx_types::{
    Accept, ArchiveFormat, CompressJob, Compressor, ExtractJob, Extractor, FileEntry, FileSet, Provider, TaskCtx,
    TaskError,
};

use super::convert::{NO_HANDLE, accept, answer, format, hand_over, made, wit_format, wit_path};
use super::{blocking, for_task, name};
use crate::host::refused;
use crate::runtime::{Call, Plugin};

#[derive(Debug)]
pub struct PluginExtractor {
    plugin: Arc<Plugin>,
}

impl PluginExtractor {
    #[must_use]
    pub fn new(plugin: Arc<Plugin>) -> Self {
        Self { plugin }
    }
}

impl Provider for PluginExtractor {
    fn id(&self) -> &str {
        name(&self.plugin)
    }
}

#[async_trait]
impl Extractor for PluginExtractor {
    fn handles(&self, file: &FileEntry) -> Accept {
        let asked = wit::TaskFile { file: NO_HANDLE, path: wit_path(&file.path), size: file.size };
        accept(blocking(|| async {
            let call = self.plugin.call(Call::default(), |mut store, pre| async move {
                let plugin = ExtractorPre::new(pre)?.instantiate_async(&mut store).await?;
                plugin.call_handles(&mut store, &asked).await
            });
            call.await.ok().flatten()
        }))
    }

    async fn extract(&self, job: &ExtractJob, ctx: &TaskCtx) -> Result<FileSet, TaskError> {
        let call = self.plugin.call(for_task(ctx), |mut store, pre| async move {
            let archive = hand_over(store.data_mut(), std::slice::from_ref(&job.archive))?.pop();
            let archive = archive.ok_or_else(|| refused("no archive"))?;
            let password = job.password.as_ref().map(|p| p.expose().to_owned());
            let extract = wit::ExtractJob { archive, into: wit_path(&job.into), password, limit: job.limit };
            let plugin = ExtractorPre::new(pre)?.instantiate_async(&mut store).await?;
            plugin.call_extract(&mut store, &extract).await
        });
        made(&ctx.folder, answer(call.await)?)
    }
}

#[derive(Debug)]
pub struct PluginCompressor {
    plugin: Arc<Plugin>,
    formats: Vec<ArchiveFormat>,
}

impl PluginCompressor {
    #[must_use]
    pub fn new(plugin: Arc<Plugin>) -> Self {
        let formats = blocking(|| async {
            let call = plugin.call(Call::default(), |mut store, pre| async move {
                let plugin = CompressorPre::new(pre)?.instantiate_async(&mut store).await?;
                plugin.call_formats(&mut store).await
            });
            call.await.unwrap_or_default()
        });
        let formats = formats.unwrap_or_default().into_iter().map(format).collect();
        Self { plugin, formats }
    }
}

impl Provider for PluginCompressor {
    fn id(&self) -> &str {
        name(&self.plugin)
    }

    fn plugin(&self) -> bool {
        true
    }
}

#[async_trait]
impl Compressor for PluginCompressor {
    fn formats(&self) -> &[ArchiveFormat] {
        &self.formats
    }

    async fn compress(&self, job: CompressJob, ctx: &TaskCtx) -> Result<FileSet, TaskError> {
        let call = self.plugin.call(for_task(ctx), |mut store, pre| async move {
            let files = hand_over(store.data_mut(), &job.files.files)?;
            let compress = wit::CompressJob {
                files,
                source: wit_path(&job.source),
                output: wit_path(&job.output),
                format: wit_format(job.format),
                password: job.password.as_ref().map(|p| p.expose().to_owned()),
                volume_size: job.volume_size,
            };
            let plugin = CompressorPre::new(pre)?.instantiate_async(&mut store).await?;
            plugin.call_compress(&mut store, &compress).await
        });
        made(&ctx.folder, answer(call.await)?)
    }
}
