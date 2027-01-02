//! `import`: stores WZML-X's unfinished tasks as RMLX's, which the next start reports and clears.

use bson::Document;
use rmlx_engine::args::link::classify;
use rmlx_store::StoredTask;
use rmlx_types::{ChatRef, Destination, EngineHint, Origin, State, TaskId, TaskOptions, TaskSpec};

use super::{Ctx, int};
use crate::MigrateError;

pub(crate) async fn import(ctx: &mut Ctx, docs: &[Document]) -> Result<(), MigrateError> {
    let owner = int(ctx.wz.get("OWNER_ID"));
    for (n, doc) in (1..).zip(docs) {
        let link = doc.get_str("link").or_else(|_| doc.get_str("_id")).unwrap_or_default();
        let user = int(doc.get("user_id")).filter(|&id| id > 0).or(owner);
        let (Some(source), Some(chat), Some(user)) = (classify(link), int(doc.get("cid")), user) else {
            ctx.report.note(format!("unfinished task {n}: its link or chat can't be read; kept in `legacy`"));
            let id = super::id_text(doc).unwrap_or_else(|| n.to_string());
            ctx.keep("tasks", &id, doc.clone()).await?;
            continue;
        };
        let command = doc.get_str("command").unwrap_or_default();
        let dest = if command.contains("leech") {
            Destination::leech()
        } else if ctx.wz.get_str("DEFAULT_UPLOAD") == Ok("gd") {
            Destination::GDrive { id: None, index: None }
        } else {
            Destination::Rclone { path: None }
        };
        let spec = TaskSpec {
            owner: ctx.auth.identify(user).await?,
            origin: Origin::Telegram {
                chat: ChatRef { chat, thread: None },
                message: int(doc.get("reply_to_msg_id")).unwrap_or_default(),
            },
            source,
            engine: EngineHint::Auto,
            opts: TaskOptions::default(),
            dest,
        };
        ctx.store.save(&StoredTask { id: TaskId(n), spec, state: State::QueuedDownload, paid: 0, sent: None }).await?;
        ctx.report.count("tasks");
    }
    Ok(())
}
