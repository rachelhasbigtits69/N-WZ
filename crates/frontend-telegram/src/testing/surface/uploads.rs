//! Permission test of each upload destination by role through `Core::submit`.

use std::sync::Arc;

use async_trait::async_trait;
use rmlx_engine::registry::Registry;
use rmlx_types::{
    Accept, Destination, Downloader, Provider, Role, StoredLookup, TaskCtx, TaskError, TgTarget, UploadJob, Uploaded,
    Uploader,
};

use super::{Caller, GROUP, MAGNET, outcome};
use crate::client::transport::{Incoming, Message, MessageRef, Sent, User};
use crate::dispatch::router::Router;
use crate::testing::{Harness, Hold, OWNER};

const UPLOADS: &[(&str, &str, Option<Role>)] = &[
    ("mirror", "-up 0AbCdEfGhIjKlMnOpQr", Some(Role::User)),
    ("mirror", "-up 1XyZxYzXyZxYzXyZxYz", Some(Role::Sudo)),
    ("mirror", "-up mtp:1XyZxYzXyZxYzXyZxYz", Some(Role::User)),
    ("mirror", "-up gd:Mirrors/sub", Some(Role::User)),
    ("mirror", "-up s3:other", Some(Role::Sudo)),
    ("mirror", "-up mrcc:s3:other", Some(Role::User)),
    ("mirror", "-up films", Some(Role::User)),
    ("leech", "-ud -100777", None),
];

const UPLOAD_CONFIG: &str = "GDRIVE_ID = \"0AbCdEfGhIjKlMnOpQr\"
RCLONE_PATH = \"gd:Mirrors\"
                             UPLOAD_PATHS = \"{'films': 's3:films'}\"";
const NOT_MEMBER: i64 = -100_777;

struct Members;

impl Provider for Members {
    fn id(&self) -> &str {
        "members"
    }
}

#[async_trait]
impl Uploader for Members {
    fn accepts(&self, _: &Destination) -> Accept {
        Accept::Yes(1)
    }

    async fn upload(&self, _: &UploadJob, ctx: &TaskCtx) -> Result<Uploaded, TaskError> {
        ctx.cancel.cancelled().await;
        Err(TaskError::Cancelled)
    }

    async fn preflight(&self, job: &UploadJob, _: &dyn StoredLookup) -> Result<(), TaskError> {
        match &job.dest {
            Destination::Telegram { chat: Some(TgTarget::Chat(chat)), .. } if chat.chat == NOT_MEMBER => {
                Err(TaskError::with_args("ul_dump.not_member", &[("chat", &NOT_MEMBER.to_string())], "not a member"))
            }
            _ => Ok(()),
        }
    }
}

async fn upload_mismatches(table: &[(&str, &str, Option<Role>)]) -> Vec<String> {
    let mut wrong = Vec::new();
    for &(command, flags, least) in table {
        for (caller, role) in [(Caller::Owner, Role::Owner), (Caller::Sudo, Role::Sudo), (Caller::User, Role::User)] {
            let (mut downloaders, mut uploaders) = (Registry::new([]), Registry::new([]));
            downloaders.register(Arc::new(Hold) as Arc<dyn Downloader>);
            uploaders.register(Arc::new(Members) as Arc<dyn Uploader>);
            let h = Harness::with_providers(UPLOAD_CONFIG, downloaders, uploaders).await;
            let id = caller.enter(&h).await.unwrap();
            let mut message = Message::new(MessageRef { chat: GROUP, id: 5 }, format!("/{command} {MAGNET} {flags}"));
            message.sender = Some(User { id, name: "u".into(), username: None, ..User::default() });
            let (sent, _) = outcome(&h, &Router::new(), Incoming::Message(message)).await;
            let submitted = !h.ctx.core.list(&h.actor(OWNER).await, None, true).await.unwrap().is_empty();
            let place = flags.rsplit(' ').next().unwrap_or_default();
            let refused = sent.iter().any(
                |s| matches!(s, Sent::Send { reply_to: Some(5), rendered, .. } if rendered.text().contains(place)),
            );
            if submitted != least.is_some_and(|least| role >= least) || submitted == refused {
                wrong.push(format!("/{command} {flags} as {caller:?}: submitted {submitted}, got {sent:?}"));
            }
        }
    }
    wrong
}

#[tokio::test]
async fn every_upload_destination_as_every_role_matches_the_table() {
    let wrong = upload_mismatches(UPLOADS).await;
    assert!(
        wrong.is_empty(),
        "{}",
        wrong.join(
            "
"
        )
    );
}

#[tokio::test]
async fn changing_one_destination_rule_fails_it() {
    let wrong = upload_mismatches(&[("mirror", "-up s3:other", Some(Role::User))]).await;
    assert_eq!(wrong.len(), 1, "{wrong:?}");
    assert!(wrong[0].starts_with("/mirror -up s3:other as User"), "{wrong:?}");
}
