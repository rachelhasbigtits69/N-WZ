//! Tests that a user's clone stays on their own config and never opens the bot's.

#![expect(clippy::unwrap_used, reason = "the helpers fail the test as a #[test] would")]

#[expect(dead_code)]
#[path = "support/fake.rs"]
mod fake;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use fake::{Stored, With};
use rmlx_provider_rclone::RcloneClone;
use rmlx_testkit::Env;
use rmlx_types::{
    Authority, CloneJob, Cloner, Content, Destination, FileScope, LinkKind, Origin, Role, Source, StoredFile, TaskCtx,
    TaskError, TaskFiles, TaskOptions, UserId,
};

struct Asked {
    stored: Stored,
    scopes: Mutex<Vec<FileScope>>,
}

#[async_trait]
impl TaskFiles for Asked {
    async fn copy_in(&self, file: StoredFile, scope: FileScope) -> Result<Option<PathBuf>, TaskError> {
        self.scopes.lock().unwrap().push(scope);
        self.stored.copy_in(file, scope).await
    }
}

fn cloner() -> RcloneClone {
    RcloneClone::new(PathBuf::from(env!("CARGO_BIN_EXE_fake-rclone")), Arc::new(With(vec![])))
}

fn job(source: &str, dest: &str) -> CloneJob {
    CloneJob {
        source: Source::RclonePath(source.into()),
        dest: Destination::Rclone { path: Some(dest.into()) },
        opts: TaskOptions::default(),
        origin: Origin::Api { token: 0 },
        owner: UserId(7),
        role: Role::User,
        authority: Authority::default(),
    }
}

fn ctx(env: &Env, own: Option<String>) -> (TaskCtx, Arc<Asked>) {
    let asked =
        Arc::new(Asked { stored: Stored { folder: env.folder(), own, ..Stored::default() }, scopes: Mutex::default() });
    (TaskCtx { files: asked.clone(), ..env.ctx() }, asked)
}

fn key(error: TaskError) -> String {
    match error {
        TaskError::Failed { key, .. } => key,
        TaskError::Cancelled => "cancelled".into(),
    }
}

#[tokio::test]
async fn an_mrcc_clone_uses_the_users_config() {
    let env = Env::start().await.unwrap();
    let conf = "[alpha]\ntype = drive\nfiles = x/f.bin:100 x/g.bin:50\n[beta]\ntype = drive\n";
    let (ctx, asked) = ctx(&env, Some(conf.into()));

    let done = cloner().copy(&job("mrcc:alpha:x", "mrcc:beta:"), &ctx).await.unwrap();

    assert_eq!(*asked.scopes.lock().unwrap(), [FileScope::Own], "only the user's config was read");
    assert_eq!(done.path.as_deref(), Some("beta:x"));
    assert_eq!((done.file_count, done.folder_count, done.content), (2, 0, Some(Content::Folder)));
    let link = &done.links[0];
    assert_eq!(
        (link.name.as_str(), link.url.as_str(), link.kind, link.size),
        ("x", "https://drive.google.com/drive/folders/id-x", LinkKind::Cloud, Some(150))
    );
    assert!(env.folder().join(".remote/beta/x/f.bin").exists());
    assert!(!env.folder().join(".stored/rclone_7.conf").exists(), "the config copy is deleted");
    let end = ctx.progress.snapshot();
    assert_eq!((end.done, end.total, end.detail.name.as_str(), end.detail.engine.as_str()), (150, 150, "x", "RClone"));
}

#[tokio::test]
async fn a_users_clone_never_opens_the_bots_config() {
    let env = Env::start().await.unwrap();
    let (ctx, asked) = ctx(&env, Some("[alpha]\ntype = drive\n[beta]\ntype = drive\n".into()));

    assert_eq!(key(cloner().copy(&job("alpha:x", "beta:"), &ctx).await.unwrap_err()), "gate.owner_cloud");
    assert_eq!(key(cloner().copy(&job("mrcc:alpha:x", "beta:"), &ctx).await.unwrap_err()), "ul_rclone.same_config");
    assert!(asked.scopes.lock().unwrap().is_empty(), "no config was read before the failures");
}
