//! Tests Drive downloads: folders, exports, retries, credentials and service-account rotation.

#[path = "support/drive.rs"]
mod drive;

use std::future::poll_fn;
use std::path::PathBuf;
use std::pin::pin;
use std::sync::Arc;
use std::time::{Duration, Instant};

use drive::{DOC, FOLDER, FakeDrive, Node, OnFake, Stored, accounts, file, pickle};
use rmlx_testkit::Env;
use rmlx_types::{Authority, DownloadJob, Downloader, Role, Source, TaskCtx, TaskError};

fn folder(name: &str, parent: Option<&str>) -> Node {
    Node { name: name.into(), mime: FOLDER.into(), parent: parent.map(Into::into), ..Node::default() }
}

fn owner_files(env: &Env, drive: &FakeDrive) -> Stored {
    Stored { bot_token: Some(pickle("bot", &drive.token_uri())), folder: env.folder(), ..Stored::default() }
}

fn paths(files: &rmlx_types::FileSet) -> Vec<PathBuf> {
    files.files.iter().map(|f| f.path.clone()).collect()
}

#[tokio::test]
async fn a_folder_arrives_whole_with_its_total_known_before_the_first_byte() {
    let env = Env::start().await.unwrap();
    let drive = FakeDrive::start([
        ("show", folder("Show", None)),
        ("a", file("b.mkv", Some("show"), &[1; 10])),
        ("sub", folder("Sub", Some("show"))),
        ("c", file("c.mkv", Some("sub"), &[2; 20])),
        (
            "t",
            Node {
                name: "link.mkv".into(),
                parent: Some("show".into()),
                shortcut: Some(("x".into(), "video/mp4".into())),
                ..Node::default()
            },
        ),
        ("x", file("target.mkv", None, &[3; 30])),
        ("d", Node { name: "Notes".into(), mime: DOC.into(), parent: Some("show".into()), ..Node::default() }),
    ]);
    let on = OnFake { stored: Arc::new(owner_files(&env, &drive)), drive };
    let (ctx, job) =
        (env.ctx(), DownloadJob::owner(Source::GDriveId("tp:https://drive.google.com/drive/folders/show".into())));

    let mut call = pin!(on.download(&job, &ctx));
    let mut first_total = None;
    let done = poll_fn(|cx| {
        let poll = call.as_mut().poll(cx);
        let now = ctx.progress.snapshot();
        if now.done > 0 && first_total.is_none() {
            first_total = Some(now.total);
        }
        poll
    })
    .await
    .unwrap();

    assert_eq!(first_total, Some(60));
    let show = PathBuf::from("Show");
    let want = [show.join("Notes.pdf"), show.join("Sub").join("c.mkv"), show.join("b.mkv"), show.join("link.mkv")];
    assert_eq!(paths(&done.files), want);
    assert_eq!(std::fs::read(env.folder().join("Show/Sub/c.mkv")).unwrap(), [2; 20]);
    assert_eq!(std::fs::read(env.folder().join("Show/link.mkv")).unwrap(), [3; 30]);
    assert_eq!(std::fs::read(env.folder().join("Show/Notes.pdf")).unwrap(), b"PDF of Notes");
    assert_eq!(ctx.progress.snapshot().total, done.files.total_size());
}

#[tokio::test]
async fn two_503s_then_a_200_succeeds() {
    let env = Env::start().await.unwrap();
    let drive = FakeDrive::start([("f", file("a.mp4", None, &[9; 100]))]);
    drive.state.lock().unwrap().fail_media = 2;
    let on = OnFake { stored: Arc::new(owner_files(&env, &drive)), drive };
    let started = Instant::now();
    let done = on
        .download(&DownloadJob::owner(Source::GDriveId("tp:https://drive.google.com/open?id=f".into())), &env.ctx())
        .await;
    assert_eq!(paths(&done.unwrap().files), [PathBuf::from("a.mp4")]);
    assert!(started.elapsed() >= Duration::from_secs(1), "the second retry waits");
}

#[tokio::test]
async fn a_user_rate_limit_that_passes_doesnt_fail_the_download() {
    let env = Env::start().await.unwrap();
    let drive = FakeDrive::start([("f", file("a.mp4", None, &[9; 100]))]);
    drive.limit_for("user-bot", Duration::from_millis(500));
    let on = OnFake { stored: Arc::new(owner_files(&env, &drive)), drive };
    let job = DownloadJob::owner(Source::GDriveId("tp:https://drive.google.com/open?id=f".into()));
    assert_eq!(paths(&on.download(&job, &env.ctx()).await.unwrap().files), [PathBuf::from("a.mp4")]);
}

fn with_accounts(env: &Env, drive: &FakeDrive, emails: &[&str]) -> Stored {
    Stored { accounts: Some(accounts(emails, &drive.token_uri())), ..owner_files(env, drive) }
}

#[tokio::test]
async fn a_rate_limit_moves_to_the_next_account_until_each_was_tried() {
    let env = Env::start().await.unwrap();
    let drive = FakeDrive::start([("f", file("a.mp4", None, &[9; 100]))]);
    drive.state.lock().unwrap().limited = ["sa-a@x", "sa-b@x"].map(String::from).into();
    let on = OnFake { stored: Arc::new(with_accounts(&env, &drive, &["a@x", "b@x", "c@x"])), drive };
    let job = DownloadJob::owner(Source::GDriveId("sa:https://drive.google.com/open?id=f".into()));

    on.download(&job, &env.ctx()).await.unwrap();
    assert_eq!(on.drive.seen().last().map(String::as_str), Some("sa-c@x"));

    on.drive.state.lock().unwrap().limited.insert("sa-c@x".into());
    let Err(TaskError::Failed { key, .. }) = on.download(&job, &env.ctx()).await else {
        panic!("every account failed")
    };
    assert_eq!(key, "dl_gdrive.count_failed");
}

#[tokio::test]
async fn a_user_reads_with_their_own_token_and_never_the_owners() {
    let env = Env::start().await.unwrap();
    let drive = FakeDrive::start([("f", file("a.mp4", None, &[9; 100]))]);
    let stored =
        Stored { own_token: Some(pickle("mine", &drive.token_uri())), ..with_accounts(&env, &drive, &["a@x"]) };
    let on = OnFake { stored: Arc::new(stored), drive };
    let user = |link: &str| DownloadJob {
        role: Role::User,
        authority: Authority::default(),
        ..DownloadJob::owner(Source::GDriveId(link.into()))
    };
    let ctx: TaskCtx = env.ctx();

    on.download(&user("mtp:https://drive.google.com/open?id=f"), &ctx).await.unwrap();
    assert!(on.drive.seen().iter().all(|t| t == "user-mine"), "{:?}", on.drive.seen());

    for link in [
        "https://drive.google.com/open?id=f",
        "tp:https://drive.google.com/open?id=f",
        "sa:https://drive.google.com/open?id=f",
    ] {
        let Err(TaskError::Failed { key, .. }) = on.download(&user(link), &ctx).await else {
            panic!("{link} was read")
        };
        assert_eq!(key, "gate.owner_cloud");
    }
}

#[tokio::test]
#[ignore = "needs RMLX_E2E_TOKEN_PICKLE (a path) and RMLX_E2E_GDRIVE_ID"]
async fn a_real_drive_id_downloads() {
    let env = Env::start().await.unwrap();
    let token = std::fs::read(std::env::var("RMLX_E2E_TOKEN_PICKLE").expect("set RMLX_E2E_TOKEN_PICKLE")).unwrap();
    let stored = Stored { bot_token: Some(token), folder: env.folder(), ..Stored::default() };
    let ctx = TaskCtx { files: Arc::new(stored), ..env.ctx() };
    let job = DownloadJob::owner(Source::GDriveId(format!(
        "tp:{}",
        std::env::var("RMLX_E2E_GDRIVE_ID").expect("set RMLX_E2E_GDRIVE_ID")
    )));
    let done = rmlx_provider_gdrive::GDrive::new(false).download(&job, &ctx).await.unwrap();
    assert!(done.files.total_size() > 0);
}
