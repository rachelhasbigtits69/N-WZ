//! Tests that a mirror uploads to the set category, a user only to the owner's drives, and that Cancel changes nothing.

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use rmlx_engine::core::CoreError;
use rmlx_engine::registry::Registry;
use rmlx_types::{
    Accept, Destination, DownloadJob, Downloaded, Downloader, EngineHint, FileEntry, FileKind, FileSet, Origin,
    Provider, Source, TaskCtx, TaskError, TaskOptions, TaskSpec, UploadJob, Uploaded, Uploader,
};
use tokio::sync::Semaphore;

use super::category;
use crate::client::transport::Sent;
use crate::commands::tasks::destination::picker::dest_press;
use crate::dispatch::handler::HandlerError;
use crate::testing::{CHAT, Harness, OWNER, call, press, sent, submit};

const USER: i64 = 303;
const DRIVE: &str = "0AbCdEfGhIjKlMnOpQr";

#[derive(Debug)]
struct Record {
    release: Semaphore,
    uploads: Mutex<Vec<Destination>>,
}

impl Provider for Record {
    fn id(&self) -> &str {
        "record"
    }
}

#[async_trait]
impl Downloader for Record {
    fn accepts(&self, _: &Source, _: &EngineHint) -> Accept {
        Accept::Yes(1)
    }

    async fn download(&self, _: &DownloadJob, ctx: &TaskCtx) -> Result<Downloaded, TaskError> {
        self.release.acquire().await.map_err(|_| TaskError::Cancelled)?.forget();
        let failed = |e: std::io::Error| TaskError::failed("prompt.timeout", e.to_string());
        tokio::fs::create_dir_all(&ctx.folder).await.map_err(failed)?;
        tokio::fs::write(ctx.folder.join("a.bin"), b"x").await.map_err(failed)?;
        Ok(FileSet::from(vec![FileEntry::new("a.bin", 1, FileKind::Other)]).into())
    }
}

#[async_trait]
impl Uploader for Record {
    fn accepts(&self, _: &Destination) -> Accept {
        Accept::Yes(1)
    }

    async fn upload(&self, job: &UploadJob, _: &TaskCtx) -> Result<Uploaded, TaskError> {
        self.uploads.lock().unwrap().push(job.dest.clone());
        Ok(Uploaded::default())
    }
}

async fn run(h: &Harness, args: &str) -> Result<(), HandlerError> {
    category(Arc::clone(&h.ctx), call(h, USER, "category", args).await).await
}

fn refused(result: Result<(), HandlerError>) -> String {
    match result {
        Err(HandlerError::Core(CoreError::Refused(r))) => r.key.to_owned(),
        other => format!("{other:?}"),
    }
}

#[tokio::test]
async fn a_mirror_uploads_to_the_category_set_and_a_user_only_to_the_owners_drives() {
    let record = Arc::new(Record { release: Semaphore::new(0), uploads: Mutex::default() });
    let (mut downloaders, mut uploaders) = (Registry::new([]), Registry::new([]));
    downloaders.register(Arc::clone(&record) as Arc<dyn Downloader>);
    uploaders.register(Arc::clone(&record) as Arc<dyn Uploader>);
    let h = Harness::with_providers(&format!("GDRIVE_ID = \"{DRIVE}\""), downloaders, uploaders).await;
    let owner = h.actor(OWNER).await;
    let user = h.actor(USER).await;
    h.ctx.core.authorize_user(&owner, None, user.user).await.unwrap();

    let leech = submit(&h, user, CHAT, 1, "magnet:l").await;
    assert_eq!(refused(run(&h, &format!("{} -id {DRIVE}", leech.0)).await), "tg_select.cannot_change");

    let spec = TaskSpec {
        owner: user.user,
        origin: Origin::Telegram { chat: CHAT, message: 2 },
        source: Source::Magnet("magnet:m".into()),
        engine: EngineHint::Auto,
        opts: TaskOptions::default(),
        dest: Destination::Rclone { path: None },
    };
    let mirror = h.ctx.core.submit(&user, Some(CHAT), spec).await.unwrap();
    let foreign = format!("{} -id https://drive.google.com/drive/folders/1ZyXwVuTsRqPoNmLkJiHgFeDcBa98765", mirror.0);
    assert_eq!(refused(run(&h, &foreign).await), "gate.owner_destination", "not a drive the owner offered");

    h.fake.take();
    let asked = call(&h, USER, "category", &mirror.0.to_string()).await;
    let asking = tokio::spawn(category(Arc::clone(&h.ctx), asked));
    let (at, page) = loop {
        if let Some(Sent::Send { at, rendered, .. }) = h.fake.take().pop() {
            break (at, rendered.to_string());
        }
        tokio::task::yield_now().await;
    };
    assert!(page.contains("Default") && !page.contains("Root"), "the same folder is offered once: {page}");
    let cancel = press(&h, USER, at, "dest:cancel").await.unwrap();
    dest_press(Arc::clone(&h.ctx), cancel).await.unwrap();
    asking.await.unwrap().unwrap();
    assert_eq!(sent(h.fake.take().last().unwrap()).1.text(), "The upload folder stays as it was.");
    assert!(h.ctx.core.task(mirror).is_some(), "Cancel leaves the running task alone");

    run(&h, &format!("{} -id {DRIVE} -index https://index.example/0:", mirror.0)).await.unwrap();
    let said: Vec<String> = h.fake.take().iter().map(|s| sent(s).1.text()).collect();
    assert!(said.iter().any(|t| t.contains("Upload folder changed")), "{said:?}");

    record.release.add_permits(2);
    while h.ctx.core.task(mirror).is_some() {
        tokio::task::yield_now().await;
    }
    let index = Some("https://index.example/0:".to_owned());
    assert!(record.uploads.lock().unwrap().contains(&Destination::GDrive { id: Some(DRIVE.into()), index }));
}
