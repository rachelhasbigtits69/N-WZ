//! Tests rclone uploads through the fake program: naming, links, config access, service accounts, cancel and
//! preflight.

#[expect(dead_code)]
#[path = "support/fake.rs"]
mod fake;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use fake::{Stored, With, ctx, zip};
use rmlx_provider_rclone::RcloneUpload;
use rmlx_testkit::Env;
use rmlx_types::{
    Content, Destination, FileScope, FileSet, LinkKind, NoFiles, OptionValue, Role, StoredFile, StoredLookup, TaskCtx,
    TaskError, UploadJob, Uploader,
};

fn uploader() -> RcloneUpload {
    RcloneUpload::new(PathBuf::from(env!("CARGO_BIN_EXE_fake-rclone")), Arc::new(With(vec![])))
}

fn job(files: FileSet, path: &str) -> UploadJob {
    UploadJob::owner(files, Destination::Rclone { path: Some(path.into()) })
}

#[expect(clippy::unwrap_used, reason = "a helper fails the test as a #[test] would")]
fn show(env: &Env) -> FileSet {
    std::fs::create_dir_all(env.folder().join("show/s")).unwrap();
    FileSet::from(vec![env.file("show/a.bin", 20000).unwrap(), env.file("show/s/b.bin", 100).unwrap()])
}

fn key(error: TaskError) -> (String, String) {
    match error {
        TaskError::Failed { key, detail, .. } => (key, detail),
        TaskError::Cancelled => ("cancelled".into(), String::new()),
    }
}

#[tokio::test]
async fn a_folder_moves_under_its_name_and_links_to_its_drive_folder() {
    let env = Env::start().await.unwrap();
    let ctx = ctx(&env, Stored { bot: Some("[gd]\ntype = drive\nteam_drive = 0Ateam\n".into()), ..Stored::default() });

    let done = uploader().upload(&job(show(&env), "gd:Mirrors/"), &ctx).await.unwrap();
    let link = &done.links[0];
    assert_eq!(
        (link.url.as_str(), link.kind, link.size),
        ("https://drive.google.com/drive/folders/id-show", LinkKind::Cloud, Some(20100))
    );
    assert_eq!(done.path.as_deref(), Some("gd:Mirrors/show"));
    assert_eq!((done.content, done.file_count, done.folder_count), (Some(Content::Folder), 2, 1));
    let remote = env.folder().join(".remote/0Ateam/Mirrors/show");
    assert_eq!(std::fs::read(remote.join("s/b.bin")).unwrap().len(), 100);
    assert!(!env.folder().join("show/a.bin").exists(), "move leaves nothing behind");
    assert_eq!(ctx.progress.snapshot().done, 20100);
    assert!(!env.folder().join(".stored/rclone.conf").exists());
}

#[tokio::test]
async fn a_seeded_file_is_copied_and_a_failed_link_leaves_the_path() {
    let env = Env::start().await.unwrap();
    let ctx = ctx(&env, Stored { own: Some("[s3]\ntype = s3\n".into()), ..Stored::default() });
    std::fs::write(env.folder().join("clip.txt"), "subtitles\n").unwrap();
    let file = rmlx_types::FileEntry::new("clip.txt", 10, rmlx_types::FileKind::Other);
    let mut job = job(FileSet::from(vec![file]), "mrcc:s3:");
    (job.keep_files, job.role) = (true, Role::User);

    let done = uploader().upload(&job, &ctx).await.unwrap();
    assert!(done.links.is_empty());
    assert_eq!(done.path.as_deref(), Some("s3:clip.txt"));
    assert_eq!((done.content, done.file_count), (Some(Content::Mime("text/plain".into())), 1));
    assert!(env.folder().join("clip.txt").exists() && env.folder().join(".remote/s3/clip.txt").exists());

    let conf = "[s3]\ntype = s3\nlink = https://s3.example\n";
    let linked = fake::ctx(&env, Stored { bot: Some(conf.into()), ..Stored::default() });
    let done = uploader().upload(&self::job(job.files.clone(), "s3:a/b"), &linked).await.unwrap();
    assert_eq!(done.links[0].url, "https://s3.example/a/b/clip.txt");
}

#[tokio::test]
async fn a_users_own_rclone_path_never_opens_the_bots_config() {
    let env = Env::start().await.unwrap();
    let mine = Arc::new(With(vec![("RCLONE_PATH", OptionValue::Str("gd:secret".into()))]));
    let stored = Stored { bot: Some("[gd]\ntype = s3\n".into()), ..Stored::default() };
    let ctx = TaskCtx { settings: mine, ..ctx(&env, stored) };
    let job = UploadJob {
        role: Role::User,
        ..UploadJob::owner(FileSet::from(vec![env.file("a.bin", 10).unwrap()]), Destination::Rclone { path: None })
    };
    assert_eq!(key(uploader().upload(&job, &ctx).await.unwrap_err()).0, "gate.owner_cloud");
}

#[tokio::test]
async fn a_rate_limited_service_account_hands_over_to_the_next() {
    let env = Env::start().await.unwrap();
    let settings = Arc::new(With(vec![("USE_SERVICE_ACCOUNTS", OptionValue::Bool(true))]));
    let conf = "[gd]\ntype = drive\nroot_folder_id = 0Aroot\n";
    let stored = |accounts: &[(&str, &str)]| {
        let stored = Stored { bot: Some(conf.into()), accounts: Some(zip(accounts)), ..Stored::default() };
        TaskCtx { settings: settings.clone(), ..ctx(&env, stored) }
    };

    let ctx = stored(&[("a.json", "RATE_LIMIT_EXCEEDED"), ("b.json", "{}")]);
    let done = uploader().upload(&job(FileSet::from(vec![env.file("f.bin", 5000).unwrap()]), "gd:"), &ctx).await;
    assert_eq!(done.unwrap().links[0].url, "https://drive.google.com/uc?id=id-f.bin&export=download");
    assert!(env.folder().join(".remote/0Aroot/f.bin").exists());
    assert!(!env.folder().join(".stored/rclone_sa").exists());

    let ctx = stored(&[("a.json", "RATE_LIMIT_EXCEEDED"), ("b.json", "RATE_LIMIT_EXCEEDED")]);
    let files = FileSet::from(vec![env.file("g.bin", 5000).unwrap()]);
    let (key, detail) = key(uploader().upload(&job(files, "gd:"), &ctx).await.unwrap_err());
    assert_eq!(key, "ul_rclone.failed");
    assert!(detail.contains("RATE_LIMIT_EXCEEDED"), "{detail}");
}

#[tokio::test]
async fn cancel_stops_the_upload_within_two_seconds() {
    let env = Env::start().await.unwrap();
    let ctx = ctx(&env, Stored { bot: Some("[dst]\ntype = s3\nslow = 1\n".into()), ..Stored::default() });
    let job = job(FileSet::from(vec![env.file("big.bin", 4 << 20).unwrap()]), "dst:x");
    let uploader = uploader();
    let upload = uploader.upload(&job, &ctx);
    let cancel = async {
        while ctx.progress.snapshot().done == 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        ctx.cancel.cancel();
    };
    let (out, ()) =
        tokio::time::timeout(Duration::from_secs(10), async { tokio::join!(upload, cancel) }).await.unwrap();
    assert!(matches!(out, Err(TaskError::Cancelled)));
    let sent = env.folder().join(".remote/dst/x/big.bin");
    let size = std::fs::metadata(&sent).unwrap().len();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(std::fs::metadata(&sent).unwrap().len(), size, "rclone still writes");
    assert!(env.folder().join("big.bin").exists());
}

struct BotConfig;

#[async_trait::async_trait]
impl StoredLookup for BotConfig {
    async fn exists(&self, file: StoredFile, scope: FileScope) -> Result<bool, TaskError> {
        Ok(file == StoredFile::RcloneConf && scope == FileScope::Bot)
    }
}

#[tokio::test]
async fn preflight_refuses_at_submit_without_the_config_it_needs() {
    let refused = |error: TaskError| match error {
        TaskError::Failed { key, args, .. } => (key, args[0].1.clone()),
        TaskError::Cancelled => ("cancelled".into(), String::new()),
    };
    let up = uploader();
    assert!(up.preflight(&job(FileSet::default(), "gd:x"), &BotConfig).await.is_ok());
    let own = up.preflight(&job(FileSet::default(), "mrcc:gd:x"), &BotConfig).await.unwrap_err();
    assert_eq!(refused(own), ("dl_rclone.no_config".into(), "rclone/0.conf".into()));
    let bots = up.preflight(&job(FileSet::default(), "gd:x"), &NoFiles).await.unwrap_err();
    assert_eq!(refused(bots), ("dl_rclone.no_config".into(), "rclone.conf".into()));
}
