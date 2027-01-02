//! Tests Drive remote count, delete and browse, including that a user never reads the bot's token.

#[allow(dead_code)]
#[path = "support/drive.rs"]
mod drive;

use std::sync::Arc;

use drive::{FOLDER, FakeDrive, Node, Stored, file, pickle};
use rmlx_testkit::Env;
use rmlx_types::{Count, Entry, EntryKind, Remote, RemoteRef, Role, TaskCtx, TaskError};

const SHOW: &str = "1AbCdEfGhIjKlMnOpQrStUvWxYz012345";
const SUB: &str = "2BcDeFgHiJkLmNoPqRsTuVwXyZa012345";
const MISSING: &str = "3CdEfGhIjKlMnOpQrStUvWxYzAb012345";

#[tokio::test]
async fn a_users_count_uses_only_their_own_token() {
    let env = Env::start().await.unwrap();
    let drive = FakeDrive::start([
        (SHOW, Node { name: "Show".into(), mime: FOLDER.into(), ..Node::default() }),
        ("a", file("a.mkv", Some(SHOW), &[1; 10])),
        ("b", file("b.mkv", Some(SHOW), &[2; 20])),
        (SUB, Node { name: "Sub".into(), mime: FOLDER.into(), parent: Some(SHOW.into()), ..Node::default() }),
        ("c", file("c.mkv", Some(SUB), &[3; 30])),
    ]);
    let stored = Stored {
        own_token: Some(pickle("own", &drive.token_uri())),
        bot_token: Some(pickle("bot", &drive.token_uri())),
        folder: env.folder(),
        ..Stored::default()
    };
    let ctx = TaskCtx { files: Arc::new(stored), ..env.ctx() };

    let count = rmlx_provider_gdrive::DriveRemote::new(true)
        .api(&drive.url)
        .count(&RemoteRef::Drive(format!("mtp:{SHOW}")), &ctx)
        .await
        .unwrap();

    assert_eq!(count, Count { name: "Show".into(), size: 60, mime: None, files: 3, folders: 1 });
    assert!(drive.seen().iter().all(|t| t == "user-own"), "tokens: {:?}", drive.seen());
}

#[tokio::test]
async fn a_deleted_id_answers_and_a_missing_one_gives_wzmlx_text() {
    let env = Env::start().await.unwrap();
    let drive = FakeDrive::start([
        (SHOW, Node { name: "Show".into(), mime: FOLDER.into(), ..Node::default() }),
        ("a", file("a.mkv", Some(SHOW), &[1; 10])),
    ]);
    let stored =
        Stored { bot_token: Some(pickle("bot", &drive.token_uri())), folder: env.folder(), ..Stored::default() };
    let ctx = TaskCtx { files: Arc::new(stored), ..env.ctx() };
    let remote = rmlx_provider_gdrive::DriveRemote::new(true).api(&drive.url);

    remote.delete(&RemoteRef::Drive(format!("tp:{SHOW}")), &ctx).await.unwrap();
    assert!(drive.state.lock().unwrap().nodes.is_empty(), "the node survived the delete");

    let error = remote.delete(&RemoteRef::Drive(format!("tp:{MISSING}")), &ctx).await.unwrap_err();
    match error {
        TaskError::Failed { key, .. } => assert_eq!(key, "dl_gdrive.delete_not_found"),
        other => panic!("not a not-found failure: {other:?}"),
    }
}

#[tokio::test]
async fn a_bare_prefix_lists_drives_and_a_folder_lists_its_children_with_the_prefix() {
    let env = Env::start().await.unwrap();
    let drive = FakeDrive::start([
        (SHOW, Node { name: "Show".into(), mime: FOLDER.into(), ..Node::default() }),
        (SUB, Node { name: "Sub".into(), mime: FOLDER.into(), parent: Some(SHOW.into()), ..Node::default() }),
        ("a", file("a.mkv", Some(SHOW), &[1; 10])),
    ]);
    drive.state.lock().unwrap().drives = vec![("0A".into(), "Team".into())];
    let stored =
        Stored { own_token: Some(pickle("own", &drive.token_uri())), folder: env.folder(), ..Stored::default() };
    let ctx = TaskCtx { files: Arc::new(stored), ..env.ctx() };
    let remote = rmlx_provider_gdrive::DriveRemote::new(true).api(&drive.url);

    let drives = remote.browse(&RemoteRef::Drive("mtp:".into()), EntryKind::Both, Role::User, &ctx).await.unwrap();
    assert_eq!(
        drives,
        vec![
            Entry { name: "root".into(), id: "mtp:root".into(), folder: true, size: None, mime: Some(FOLDER.into()) },
            Entry { name: "Team".into(), id: "mtp:0A".into(), folder: true, size: None, mime: Some(FOLDER.into()) },
        ]
    );

    let folders =
        remote.browse(&RemoteRef::Drive(format!("mtp:{SHOW}")), EntryKind::Folders, Role::User, &ctx).await.unwrap();
    assert_eq!(
        folders,
        vec![Entry {
            name: "Sub".into(),
            id: format!("mtp:{SUB}"),
            folder: true,
            size: None,
            mime: Some(FOLDER.into())
        }]
    );
}
