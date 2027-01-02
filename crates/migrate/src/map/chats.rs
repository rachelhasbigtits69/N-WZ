//! Imports authorized chats from WZML-X. `import`: a chat's authorization and allowed topics.

use bson::{Bson, Document};
use rmlx_store::Chat;
use rmlx_types::ChatRef;

use super::{Ctx, int};
use crate::MigrateError;

pub(crate) async fn import(ctx: &mut Ctx, chat: i64, mut doc: Document) -> Result<(), MigrateError> {
    let authorized = doc.get("AUTH").and_then(Bson::as_bool) == Some(true);
    let threads: Vec<i64> = match doc.get("thread_ids") {
        Some(Bson::Array(ids)) => ids.iter().filter_map(|id| int(Some(id))).collect(),
        _ => Vec::new(),
    };
    if authorized {
        doc.remove("AUTH");
        doc.remove("thread_ids");
        let chats: Vec<_> = match threads.as_slice() {
            [] => vec![ChatRef { chat, thread: None }],
            topics => topics.iter().map(|&thread| ChatRef { chat, thread: Some(thread) }).collect(),
        };
        for chat in chats {
            ctx.store.save(&Chat { chat, authorized: true, dump: false }).await?;
            ctx.report.count("chats");
        }
    }
    ctx.keep("users", &chat.to_string(), doc).await
}
