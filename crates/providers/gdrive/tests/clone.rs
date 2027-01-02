//! Tests Drive cloning: folder trees, cancel cleanup, and a user staying on their own storage.

#![expect(clippy::unwrap_used, reason = "the helpers fail the test as a #[test] would")]

#[allow(dead_code)]
#[path = "support/drive.rs"]
mod drive;

use std::sync::Arc;

use drive::upload::Map;
use drive::{Cancel, FOLDER, FakeDrive, Node, Stored, file, pickle};
use rmlx_provider_gdrive::DriveClone;
use rmlx_testkit::Env;
use rmlx_types::{
    Authority, CloneJob, Cloner, Content, Destination, Link, LinkKind, Origin, Role, Source, TaskCtx, TaskError,
    TaskOptions, UserId,
};

const SRC: &str = "1AbCdEfGhIjKlMnOpQrStUvWxYz012345";

fn folder(name: &str, parent: Option<&str>) -> Node {
    Node { name: name.into(), mime: FOLDER.into(), parent: parent.map(Into::into), ..Node::default() }
}

fn job(link: &str, dest: &str, authority: Authority) -> CloneJob {
    CloneJob {
        source: Source::GDriveId(link.into()),
        dest: Destination::GDrive { id: Some(dest.into()), index: None },
        opts: TaskOptions::default(),
        origin: Origin::Api { token: 0 },
        owner: UserId(0),
        role: Role::Owner,
        authority,
    }
}

fn ctx(env: &Env, drive: &FakeDrive) -> TaskCtx {
    let stored =
        Stored { bot_token: Some(pickle("bot", &drive.token_uri())), folder: env.folder(), ..Stored::default() };
    TaskCtx { files: Arc::new(stored), ..env.ctx() }
}

fn cloner(drive: &FakeDrive) -> DriveClone {
    DriveClone::new(Arc::new(Map::default()), true).api(&drive.url)
}

fn nodes(drive: &FakeDrive) -> std::collections::HashMap<String, Node> {
    drive.state.lock().unwrap().nodes.clone()
}

#[tokio::test]
async fn a_folder_of_two_files_clones_into_a_new_folder() {
    let env = Env::start().await.unwrap();
    let drive = FakeDrive::start([
        (SRC, folder("Show", None)),
        ("a", file("a.mkv", Some(SRC), &[1; 10])),
        ("b", file("b.mkv", Some(SRC), &[2; 20])),
    ]);
    let ctx = ctx(&env, &drive);

    let done = cloner(&drive).copy(&job(&format!("tp:{SRC}"), "tp:dest", Authority::ALL), &ctx).await.unwrap();

    let all = nodes(&drive);
    let (root, _) = all
        .iter()
        .find(|(_, n)| n.name == "Show" && n.parent.as_deref() == Some("dest"))
        .expect("no folder cloned under the destination");
    let mut copied: Vec<_> = all
        .values()
        .filter(|n| n.parent.as_deref() == Some(root.as_str()))
        .map(|n| (n.name.clone(), n.body.clone()))
        .collect();
    copied.sort();
    assert_eq!(copied, [("a.mkv".to_owned(), vec![1; 10]), ("b.mkv".to_owned(), vec![2; 20])]);
    assert_eq!((done.file_count, done.folder_count, done.content), (2, 0, Some(Content::Folder)));
    assert_eq!(
        done.links,
        [Link {
            name: "Show".into(),
            url: format!("https://drive.google.com/drive/folders/{root}"),
            kind: LinkKind::Cloud,
            size: None
        }]
    );
}

#[tokio::test]
async fn a_clone_keeps_each_folder_and_its_name() {
    let env = Env::start().await.unwrap();
    let drive = FakeDrive::start([
        (SRC, folder("Show", None)),
        ("s1", folder("AC/DC: Live?", Some(SRC))),
        ("s2", folder("AC/DC: Live?", Some(SRC))),
        ("a", file("a.mkv", Some("s1"), &[1; 10])),
        ("b", file("b.mkv", Some("s2"), &[2; 20])),
    ]);
    let ctx = ctx(&env, &drive);
    cloner(&drive).copy(&job(&format!("tp:{SRC}"), "tp:dest", Authority::ALL), &ctx).await.unwrap();

    let all = nodes(&drive);
    let (root, _) = all.iter().find(|(_, n)| n.name == "Show" && n.parent.as_deref() == Some("dest")).unwrap();
    let mut held: Vec<Vec<String>> = all
        .iter()
        .filter(|(_, n)| n.name == "AC/DC: Live?" && n.parent.as_ref() == Some(root))
        .map(|(id, _)| all.values().filter(|n| n.parent.as_ref() == Some(id)).map(|n| n.name.clone()).collect())
        .collect();
    held.sort();
    assert_eq!(held, [["a.mkv"], ["b.mkv"]]);
}

#[tokio::test]
async fn a_cancel_leaves_no_folder() {
    let env = Env::start().await.unwrap();
    let drive = FakeDrive::start([
        (SRC, folder("Show", None)),
        ("a", file("a.mkv", Some(SRC), &[1; 10])),
        ("b", file("b.mkv", Some(SRC), &[2; 20])),
    ]);
    let ctx = ctx(&env, &drive);
    let cancel = ctx.cancel.clone();
    drive.state.lock().unwrap().cancel_on_copy = Some(Cancel::on_copy(move || cancel.cancel()));

    let error = cloner(&drive).copy(&job(&format!("tp:{SRC}"), "tp:dest", Authority::ALL), &ctx).await.unwrap_err();

    assert_eq!(error, TaskError::Cancelled);
    assert!(
        nodes(&drive).values().all(|n| n.parent.as_deref() != Some("dest")),
        "a cloned folder or copy stayed under the destination"
    );
}

#[tokio::test]
async fn a_users_clone_stays_on_their_own_storage() {
    let env = Env::start().await.unwrap();
    let drive = FakeDrive::start([]);
    let ctx = ctx(&env, &drive);
    let user = Authority { owner_cloud: false, ..Authority::ALL };

    let same_token = cloner(&drive).copy(&job(&format!("mtp:{SRC}"), "tp:dest", user), &ctx).await.unwrap_err();
    let TaskError::Failed { key, .. } = same_token else { panic!("not a failure: {same_token:?}") };
    assert_eq!(key, "ul_gdrive.same_token");

    let borrowed = cloner(&drive).copy(&job(&format!("tp:{SRC}"), "tp:dest", user), &ctx).await.unwrap_err();
    let TaskError::Failed { key, .. } = borrowed else { panic!("not a failure: {borrowed:?}") };
    assert_eq!(key, "gate.owner_cloud");
    assert!(drive.seen().is_empty(), "the bot's token was used: {:?}", drive.seen());
}
