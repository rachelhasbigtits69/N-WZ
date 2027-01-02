//! Tests that a link a tool leaves among its files fails the task before anything is uploaded.

#[cfg(unix)]
use std::os::unix::fs::symlink as symlink_file;
#[cfg(windows)]
use std::os::windows::fs::symlink_file;
use std::sync::Arc;

use async_trait::async_trait;
use rmlx_types::{
    Accept, DownloadJob, Downloaded, Downloader, EngineHint, Executor, FileEntry, FileSet, Part, Provider, Source,
    TaskCtx, TaskError, TaskId, Uploader,
};

use super::{Engine, Log, Recording, entry, pipeline, spec, written};
use crate::registry::Registry;
use crate::runtime::pipeline::{Host, LocalExecutor, safe};

struct Links;

impl Provider for Links {
    fn id(&self) -> &str {
        "links"
    }
}

#[async_trait]
impl Downloader for Links {
    fn accepts(&self, _: &Source, _: &EngineHint) -> Accept {
        Accept::Yes(1)
    }
    async fn download(&self, _: &DownloadJob, ctx: &TaskCtx) -> Result<Downloaded, TaskError> {
        let real = written(ctx, "a.mkv", None);
        let config = ctx.folder.parent().unwrap().join("config.toml");
        symlink_file(config, ctx.folder.join("config.toml")).unwrap();
        Ok(FileSet::from(vec![real, entry("config.toml".into(), None)]).into())
    }
}

#[tokio::test]
async fn a_link_to_the_config_among_the_downloaded_files_fails_the_task_and_uploads_nothing() {
    let host = Arc::new(Recording::new(Log::default()));
    std::fs::write(host.dir.path().join("config.toml"), "BOT_TOKEN = \"1:secret\"").unwrap();
    let uploaded = Log::default();
    let mut downloaders = Registry::<dyn Downloader>::new([]);
    downloaders.register(Arc::new(Links));
    let mut uploaders = Registry::<dyn Uploader>::new([]);
    uploaders.register(Arc::new(Engine { id: "mega", uploaded: Arc::clone(&uploaded) }));
    let executor = LocalExecutor {
        pipeline: pipeline(&[]).0,
        resolvers: Arc::new(Registry::new([])),
        downloaders: Arc::new(downloaders),
        uploaders: Arc::new(uploaders),
        cloners: Arc::new(Registry::new([])),
        host: Arc::clone(&host) as Arc<dyn Host>,
    };

    let failed = executor.execute(TaskId(2), spec(EngineHint::Auto)).await;
    assert!(matches!(failed, Err(TaskError::Failed { key, .. }) if key == "pipeline.unsafe_file"));
    assert!(uploaded.lock().unwrap().is_empty());

    let ctx = host.ctx(TaskId(2)).unwrap();
    let part = |source: &str| FileEntry {
        part: Some(Part { source: source.into(), offset: 0, len: 1 }),
        ..entry(format!("{source}.001"), None)
    };
    assert!(safe::regular(&ctx, &FileSet::from(vec![part("a.mkv")])).await.is_ok());
    assert!(safe::regular(&ctx, &FileSet::from(vec![part("config.toml")])).await.is_err());
}
