//! Tests Drive uploads: resume, folders, cancel, credentials, rotation, duplicates and preflight.

#![expect(clippy::unwrap_used, reason = "the helpers fail the test as a #[test] would")]

#[allow(dead_code)]
#[path = "support/drive.rs"]
mod drive;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use drive::upload::{Map, map, uploader};
use drive::{FOLDER, FakeDrive, Node, Stored, accounts, file, pickle};
use rmlx_testkit::{Env, fixture_bytes};
use rmlx_types::{
    Content, Destination, FileEntry, FileKind, FileScope, FileSet, LinkKind, NoFiles, OptionValue, Role, StoredFile,
    StoredLookup, TaskCtx, TaskError, UploadJob, Uploader,
};
use serde_json::json;

const DEST: &str = "1AbCdEfGhIjKlMnOpQrStUvWxYz012345";

fn folder(name: &str, parent: Option<&str>) -> Node {
    Node { name: name.into(), mime: FOLDER.into(), parent: parent.map(Into::into), ..Node::default() }
}

fn owner_files(env: &Env, drive: &FakeDrive) -> Stored {
    Stored { bot_token: Some(pickle("bot", &drive.token_uri())), folder: env.folder(), ..Stored::default() }
}

fn ctx(env: &Env, stored: Stored, settings: Map) -> TaskCtx {
    TaskCtx { files: Arc::new(stored), settings: Arc::new(settings), ..env.ctx() }
}

fn to(id: &str) -> Destination {
    Destination::GDrive { id: Some(id.into()), index: None }
}

fn video(env: &Env, name: &str, size: usize) -> (FileEntry, Vec<u8>) {
    let mut bytes = b"\0\0\0\x18ftypisom".to_vec();
    bytes.extend(fixture_bytes(size - bytes.len()));
    std::fs::write(env.folder().join(name), &bytes).unwrap();
    (FileEntry::new(name, size as u64, FileKind::Video), bytes)
}

fn nodes(drive: &FakeDrive) -> HashMap<String, Node> {
    drive.state.lock().unwrap().nodes.clone()
}

#[tokio::test]
async fn a_file_resumes_at_drives_offset_after_a_5xx_and_gets_its_links() {
    let env = Env::start().await.unwrap();
    let drive = FakeDrive::start([]);
    drive.state.lock().unwrap().uploads.fail_puts = 1;
    let (entry, bytes) = video(&env, "a.mp4", 2_621_440);
    let job = UploadJob::owner(FileSet::from(vec![entry]), to("tp:dest"));
    let ctx = ctx(&env, owner_files(&env, &drive), map([("INDEX_URL", "https://idx/0:")]));

    let done = uploader(&drive, Map::default()).upload(&job, &ctx).await.unwrap();

    let (id, node) = nodes(&drive).into_iter().find(|(_, n)| n.name == "a.mp4").unwrap();
    assert_eq!((node.parent.as_deref(), node.mime.as_str()), (Some("dest"), "video/mp4"));
    assert!(node.body == bytes, "the bytes Drive holds differ");
    let state = drive.state.lock().unwrap();
    assert_eq!(state.uploads.puts, 3, "the failed chunk, then two from the half Drive kept");
    assert_eq!(state.uploads.permissions, [(id.clone(), json!({"role": "reader", "type": "anyone"}))]);
    let links: Vec<_> = done.links.iter().map(|l| (l.kind, l.url.as_str())).collect();
    let cloud = format!("https://drive.google.com/uc?id={id}&export=download");
    assert_eq!(
        links,
        [
            (LinkKind::Cloud, cloud.as_str()),
            (LinkKind::Index, "https://idx/0:/a.mp4"),
            (LinkKind::View, "https://idx/0:/a.mp4?a=view")
        ]
    );
    assert_eq!(done.content, Some(Content::Mime("video/mp4".into())));
    assert!(!env.folder().join("a.mp4").exists(), "a sent file leaves the disk");
}

#[tokio::test]
async fn a_long_upload_outlives_more_errors_than_one_chunk_may_have() {
    let env = Env::start().await.unwrap();
    let drive = FakeDrive::start([]);
    drive.state.lock().unwrap().uploads.fail_puts = 14;
    let (entry, bytes) = video(&env, "a.mp4", 12 << 20);
    let job = UploadJob::owner(FileSet::from(vec![entry]), to("tp:dest"));
    let ctx = ctx(&env, owner_files(&env, &drive), Map::default());
    uploader(&drive, Map::default()).upload(&job, &ctx).await.unwrap();
    assert!(nodes(&drive).values().any(|n| n.body == bytes));
}

fn show(env: &Env) -> FileSet {
    std::fs::create_dir_all(env.folder().join("Show/Sub")).unwrap();
    FileSet::from(vec![
        env.file("Show/a.mkv", 10).unwrap(),
        env.file("Show/Sub/b.mkv", 20).unwrap(),
        env.file("Show/Sub/c.mkv", 0).unwrap(),
    ])
}

#[tokio::test]
async fn a_folder_is_rebuilt_on_a_team_drive_with_the_categorys_index() {
    let env = Env::start().await.unwrap();
    let drive = FakeDrive::start([]);
    let dest = Destination::GDrive { id: Some("tp:dest".into()), index: Some("https://cat/0:".into()) };
    let team = Map(HashMap::from([("IS_TEAM_DRIVE", OptionValue::Bool(true))]));
    let ctx = ctx(&env, owner_files(&env, &drive), team);

    let done = uploader(&drive, Map::default()).upload(&UploadJob::owner(show(&env), dest), &ctx).await.unwrap();

    let all = nodes(&drive);
    let parent = |name: &str| {
        let node = all.values().find(|n| n.name == name).unwrap();
        all.get(node.parent.as_deref().unwrap()).map_or("?", |p| p.name.as_str())
    };
    assert_eq!([parent("a.mkv"), parent("Sub"), parent("b.mkv"), parent("c.mkv")], ["Show", "Show", "Sub", "Sub"]);
    let (root, _) = all.iter().find(|(_, n)| n.name == "Show").unwrap();
    assert_eq!(all[root].parent.as_deref(), Some("dest"));
    assert_eq!((done.file_count, done.folder_count, done.content), (3, 1, Some(Content::Folder)));
    let links: Vec<_> = done.links.iter().map(|l| l.url.clone()).collect();
    assert_eq!(links, [format!("https://drive.google.com/drive/folders/{root}"), "https://cat/0:/Show/".into()]);
    assert!(drive.state.lock().unwrap().uploads.permissions.is_empty(), "IS_TEAM_DRIVE sets no permission");
}

#[tokio::test]
async fn a_cancel_deletes_the_folder_made_on_drive() {
    let env = Env::start().await.unwrap();
    let drive = FakeDrive::start([]);
    drive.state.lock().unwrap().uploads.stall_puts = true;
    let ctx = ctx(&env, owner_files(&env, &drive), Map::default());
    let up = uploader(&drive, Map::default());
    let job = UploadJob::owner(show(&env), to("tp:dest"));

    let cancel = async {
        while drive.state.lock().unwrap().uploads.puts == 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(nodes(&drive).values().any(|n| n.name == "Show"));
        ctx.cancel.cancel();
    };
    let (out, ()) = tokio::join!(up.upload(&job, &ctx), cancel);

    assert!(matches!(out, Err(TaskError::Cancelled)), "{out:?}");
    assert!(nodes(&drive).is_empty(), "{:?}", nodes(&drive));
}

#[tokio::test]
async fn a_rate_limit_restarts_the_file_on_the_next_account_and_waits_once_each_was_tried() {
    let env = Env::start().await.unwrap();
    let drive = FakeDrive::start([]);
    drive.state.lock().unwrap().limited = ["sa-a@x", "sa-b@x"].map(String::from).into();
    let stored =
        Stored { accounts: Some(accounts(&["a@x", "b@x", "c@x"], &drive.token_uri())), ..owner_files(&env, &drive) };
    let ctx = ctx(&env, stored, Map::default());
    let (entry, bytes) = video(&env, "a.mp4", 1_500_000);
    let job = UploadJob { keep_files: true, ..UploadJob::owner(FileSet::from(vec![entry]), to("sa:dest")) };

    uploader(&drive, Map::default()).upload(&job, &ctx).await.unwrap();
    assert_eq!(drive.seen().last().map(String::as_str), Some("sa-c@x"));
    assert!(nodes(&drive).values().any(|n| n.body == bytes));

    for account in ["sa-a@x", "sa-b@x", "sa-c@x"] {
        drive.limit_for(account, Duration::from_millis(500));
    }
    uploader(&drive, Map::default()).upload(&job, &ctx).await.expect("with every account limited it waits");
}

#[tokio::test]
async fn a_user_never_borrows_the_owners_token_for_a_folder_of_their_own() {
    let env = Env::start().await.unwrap();
    let drive = FakeDrive::start([]);
    let stored = Stored { own_token: Some(pickle("mine", &drive.token_uri())), ..owner_files(&env, &drive) };
    let user = map([("GDRIVE_ID", "theirs")]);
    let ctx = ctx(&env, stored, user);
    let up = uploader(&drive, map([("GDRIVE_ID", "owners"), ("INDEX_URL", "https://idx/0:")]));
    let job = |name: &str, id: Option<&str>| UploadJob {
        role: Role::User,
        keep_files: true,
        ..UploadJob::owner(
            FileSet::from(vec![env.file(name, 10).unwrap()]),
            Destination::GDrive { id: id.map(Into::into), index: None },
        )
    };

    let done = up.upload(&job("a.bin", None), &ctx).await.unwrap();
    assert!(done.links.iter().any(|l| l.kind == LinkKind::Index), "{:?}", done.links);
    let parent = |name: &str| nodes(&drive).into_values().find(|n| n.name == name).unwrap().parent;
    assert_eq!(parent("a.bin").as_deref(), Some("owners"), "an unset folder is the bot's GDRIVE_ID");

    drive.state.lock().unwrap().seen.clear();
    let done = up.upload(&job("b.bin", Some("mtp:theirs")), &ctx).await.unwrap();
    assert!(done.links.iter().all(|l| l.kind == LinkKind::Cloud), "the bot's index isn't theirs: {:?}", done.links);
    assert_eq!(parent("b.bin").as_deref(), Some("theirs"));
    assert!(drive.seen().iter().all(|t| t == "user-mine"), "{:?}", drive.seen());

    let ctx = TaskCtx { files: Arc::new(owner_files(&env, &drive)), ..ctx };
    let Err(TaskError::Failed { key, args, .. }) = up.upload(&job("c.bin", Some("mtp:theirs")), &ctx).await else {
        panic!("uploaded without the user's token")
    };
    assert_eq!((key.as_str(), args[0].1.as_str()), ("ul_gdrive.no_token", "tokens/0.pickle"));
}

#[tokio::test]
async fn a_duplicate_comes_back_with_its_drive_index_and_view_links() {
    let env = Env::start().await.unwrap();
    let drive = FakeDrive::start([
        ("v", file("it's a.mp4", Some(DEST), &[1; 9])),
        ("w", file("it's a.mp4", Some("elsewhere"), &[1; 9])),
        ("s", folder("Show", Some(DEST))),
    ]);
    let ctx = ctx(&env, owner_files(&env, &drive), Map::default());
    let up = uploader(&drive, map([("INDEX_URL", "https://idx/0:")]));
    let job = UploadJob::owner(FileSet::default(), to(&format!("tp:{DEST}")));

    let found = up.existing("it's a.mp4", &job, &ctx).await.unwrap();
    let links: Vec<_> = found.iter().map(|l| (l.kind, l.url.as_str(), l.size)).collect();
    assert_eq!(
        links,
        [
            (LinkKind::Cloud, "https://drive.google.com/uc?id=v&export=download", Some(9)),
            (LinkKind::Index, "https://idx/0:findpath?id=v", None),
            (LinkKind::View, "https://idx/0:findpath?id=v&view=true", None),
        ]
    );
    let found = up.existing("Show", &job, &ctx).await.unwrap();
    let links: Vec<_> = found.iter().map(|l| (l.kind, l.url.as_str(), l.size)).collect();
    assert_eq!(
        links,
        [
            (LinkKind::Cloud, "https://drive.google.com/drive/folders/s", None),
            (LinkKind::Index, "https://idx/0:findpath?id=s", None),
        ]
    );
    assert!(up.existing("other.mp4", &job, &ctx).await.unwrap().is_empty());
}

#[tokio::test]
#[ignore = "needs RMLX_E2E_TOKEN_PICKLE (a path) and RMLX_E2E_GDRIVE_ID (a folder)"]
async fn a_real_drive_folder_takes_an_upload() {
    let env = Env::start().await.unwrap();
    let token = std::fs::read(std::env::var("RMLX_E2E_TOKEN_PICKLE").expect("set RMLX_E2E_TOKEN_PICKLE")).unwrap();
    let stored = Stored { bot_token: Some(token), folder: env.folder(), ..Stored::default() };
    let (entry, _) = video(&env, "rmlx-e2e.mp4", 20 << 20);
    let job = UploadJob::owner(
        FileSet::from(vec![entry]),
        to(&format!("tp:{}", std::env::var("RMLX_E2E_GDRIVE_ID").expect("set RMLX_E2E_GDRIVE_ID"))),
    );
    let up = rmlx_provider_gdrive::DriveUpload::new(Arc::new(Map::default()), false);
    let done = up.upload(&job, &ctx(&env, stored, Map::default())).await.unwrap();
    assert_eq!(done.links[0].kind, LinkKind::Cloud);
}

struct BotToken;

#[async_trait::async_trait]
impl StoredLookup for BotToken {
    async fn exists(&self, file: StoredFile, scope: FileScope) -> Result<bool, TaskError> {
        Ok(file == StoredFile::TokenPickle && scope == FileScope::Bot)
    }
}

#[tokio::test]
async fn preflight_refuses_at_submit_without_the_token_it_needs() {
    let drive = FakeDrive::start([]);
    let up = uploader(&drive, map([("GDRIVE_ID", "owners")]));
    let job = |id: Option<&str>| {
        UploadJob::owner(FileSet::default(), Destination::GDrive { id: id.map(Into::into), index: None })
    };
    let refused = |error: TaskError| match error {
        TaskError::Failed { key, args, .. } => (key, args[0].1.clone()),
        TaskError::Cancelled => ("cancelled".into(), String::new()),
    };
    assert!(up.preflight(&job(None), &BotToken).await.is_ok());
    let own = up.preflight(&job(Some("mtp:theirs")), &BotToken).await.unwrap_err();
    assert_eq!(refused(own), ("ul_gdrive.no_token".into(), "tokens/0.pickle".into()));
    let accounts = up.preflight(&job(Some("sa:x")), &NoFiles).await.unwrap_err();
    assert_eq!(refused(accounts), ("ul_gdrive.no_token".into(), "accounts".into()));
}
