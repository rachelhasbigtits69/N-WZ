//! Tests of the multi-host upload: partial and total failure, missing tokens and host name parsing.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use rmlx_types::{
    Accept, Content, Destination, FileSet, Link, LinkKind, NoFiles, OptionValue, Progress, Provider, Settings, TaskCtx,
    TaskError, TaskId, UploadJob, Uploaded, Uploader,
};
use tokio_util::sync::CancellationToken;

use super::{check, known, names, upload};
use crate::registry::Registry;
use crate::runtime::events::Events;
use crate::runtime::prompts::Prompts;

struct Map(&'static [(&'static str, &'static str)]);

impl Settings for Map {
    fn get(&self, key: &str) -> Option<OptionValue> {
        self.0.iter().find(|(name, _)| *name == key).map(|(_, value)| OptionValue::Str((*value).to_owned()))
    }
}

fn ctx(settings: Map) -> TaskCtx {
    TaskCtx {
        id: TaskId(1),
        progress: Arc::new(Progress::default()),
        cancel: CancellationToken::new(),
        folder: "downloads/1".into(),
        settings: Arc::new(settings),
        asker: Arc::new(Prompts::new(Arc::new(Events::new(1)), Duration::from_secs(1))),
        files: Arc::new(NoFiles),
        leech: None,
        media: None,
        prober: None,
        sessions: None,
    }
}

struct Fake {
    id: &'static str,
    fail: Option<TaskError>,
    seen: Arc<Mutex<Vec<Destination>>>,
}

impl Provider for Fake {
    fn id(&self) -> &str {
        self.id
    }

    fn plugin(&self) -> bool {
        self.id != "gdrive"
    }
}

#[async_trait]
impl Uploader for Fake {
    fn accepts(&self, _: &Destination) -> Accept {
        Accept::Yes(1)
    }

    async fn upload(&self, job: &UploadJob, _: &TaskCtx) -> Result<Uploaded, TaskError> {
        self.seen.lock().unwrap().push(job.dest.clone());
        match &self.fail {
            Some(error) => Err(error.clone()),
            None => Ok(Uploaded {
                links: vec![Link {
                    name: "hosted".into(),
                    url: "https://host/1".into(),
                    kind: LinkKind::Cloud,
                    size: Some(9),
                }],
                content: Some(Content::Folder),
                file_count: 2,
                folder_count: 1,
                ..Uploaded::default()
            }),
        }
    }
}

fn registry(
    seen: &Arc<Mutex<Vec<Destination>>>,
    gofile: Option<TaskError>,
    pixeldrain: Option<TaskError>,
) -> Registry<dyn Uploader> {
    let mut uploaders = Registry::<dyn Uploader>::new([]);
    for (id, fail) in [("gofile", gofile), ("pixeldrain", pixeldrain)] {
        uploaders.register(Arc::new(Fake { id, fail, seen: Arc::clone(seen) }));
    }
    uploaders
}

fn hosts(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| (*name).to_owned()).collect()
}

#[tokio::test]
async fn one_host_failing_still_ends_done_with_its_line() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let uploaders = registry(&seen, None, Some(TaskError::failed("x", "quota")));
    let ctx = ctx(Map(&[("GOFILE_TOKEN", "t")]));
    let job = UploadJob::owner(FileSet::default(), Destination::Hosts(vec![]));
    let uploaded = upload(&uploaders, &job, &hosts(&["gofile", "pixeldrain"]), &ctx).await.unwrap();

    let link = Link { name: "Gofile Link".into(), url: "https://host/1".into(), kind: LinkKind::Cloud, size: Some(9) };
    assert_eq!(uploaded.links, [link]);
    assert_eq!(uploaded.failed, [("PixelDrain".to_owned(), "quota".to_owned())]);
    assert_eq!((uploaded.file_count, uploaded.folder_count), (2, 1));
    let ext =
        |provider: &str, params: BTreeMap<String, OptionValue>| Destination::Ext { provider: provider.into(), params };
    let saw = seen.lock().unwrap();
    let gofile_params = BTreeMap::from([("GOFILE_TOKEN".to_owned(), OptionValue::Str("t".into()))]);
    assert!(saw.contains(&ext("gofile", gofile_params)));
    assert!(saw.contains(&ext("pixeldrain", BTreeMap::new())));
}

#[tokio::test]
async fn every_host_failing_fails_with_wzmlx_text() {
    let uploaders = registry(
        &Arc::new(Mutex::new(Vec::new())),
        Some(TaskError::failed("x", "a")),
        Some(TaskError::failed("x", "b")),
    );
    let ctx = ctx(Map(&[("GOFILE_TOKEN", "t")]));
    let job = UploadJob::owner(FileSet::default(), Destination::Hosts(vec![]));
    let error = upload(&uploaders, &job, &hosts(&["gofile", "pixeldrain"]), &ctx).await.unwrap_err();
    assert!(matches!(error, TaskError::Failed { key, .. } if key == "pipeline.hosts_failed"));
}

#[test]
fn a_host_without_its_plugin_or_token_is_refused() {
    let mut uploaders = Registry::<dyn Uploader>::new([]);
    for id in ["gofile", "devuploads"] {
        uploaders.register(Arc::new(Fake { id, fail: None, seen: Arc::default() }));
    }
    let refused = |name: &str| check(&hosts(&[name]), &uploaders, &Map(&[])).err().map(|r| r.key);
    assert_eq!(refused("streamtape"), Some("gate.no_host_plugin"));
    assert_eq!(refused("gofile"), Some("gate.no_gofile_token"));
    assert_eq!(refused("devuploads"), None);
}

#[test]
fn names_trim_and_default() {
    assert_eq!(names(&Map(&[("UPHOSTER_SERVICE", " gofile, pixeldrain ,")])), ["gofile", "pixeldrain"]);
    assert_eq!(names(&Map(&[])), ["gofile"]);
    assert_eq!(names(&Map(&[("UPHOSTER_SERVICE", " , ")])), ["gofile"]);
}

#[tokio::test]
async fn an_uploader_plugin_is_a_host_but_a_built_in_uploader_is_not() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let mut uploaders = Registry::<dyn Uploader>::new([]);
    for id in ["gofile", "my_host", "gdrive"] {
        uploaders.register(Arc::new(Fake { id, fail: None, seen: Arc::clone(&seen) }));
    }
    let known = known(&uploaders);
    assert_eq!(known.iter().filter(|id| *id == "gofile").count(), 1);
    assert!(known.contains(&"my_host".to_owned()) && !known.contains(&"gdrive".to_owned()), "{known:?}");

    let job = UploadJob::owner(FileSet::default(), Destination::Hosts(vec![]));
    let uploaded = upload(&uploaders, &job, &hosts(&["my_host", "gdrive"]), &ctx(Map(&[]))).await.unwrap();
    assert_eq!(uploaded.links[0].name, "My_host Link");
    assert_eq!(uploaded.failed.len(), 1);
    assert_eq!(uploaded.failed[0].0, "Gdrive");
    assert_eq!(seen.lock().unwrap().len(), 1);
}
