//! `/audit`: the owner reads the audit log. `audit`: handles the owner's command; `log`: renders the log, as a file
//! when long.

use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

use rmlx_engine::clock::local;

use crate::dispatch::handler::{Call, Ctx, Handled, HandlerError};
use crate::ui::card::facts;
use crate::ui::render::Rendered;

const NEWEST: usize = 50;
const INLINE: usize = 4000;
const OPEN: usize = 8;

pub fn audit(ctx: Arc<Ctx>, call: Call) -> Handled {
    Box::pin(async move {
        let rendered = log(&ctx, &call).await?;
        ctx.reply(&call.message, &rendered).await?;
        Ok(())
    })
}

async fn log(ctx: &Ctx, call: &Call) -> Result<Rendered, HandlerError> {
    let (core, tr) = (&ctx.core, &call.tr);
    let entries = core.audit_log(&call.actor, Some(call.message.at.chat), NEWEST).await?;
    let title = Rendered::title(tr.get("tg_audit.title", &[]));
    if entries.is_empty() {
        return Ok(title.note(tr.get("tg_audit.empty", &[])));
    }
    let mut telegram = HashMap::new();
    let mut rows = Rendered::new();
    for (i, e) in entries.iter().rev().enumerate() {
        let id = match telegram.entry(e.actor) {
            Entry::Occupied(known) => *known.get(),
            Entry::Vacant(new) => *new.insert(core.telegram_id(e.actor).await?),
        };
        let who = match (id, e.actor.0) {
            (Some(id), _) => id.to_string(),
            (None, 0) => tr.get("tg_audit.stranger", &[]),
            (None, user) => tr.get("tg_admin.users.no_telegram", &[("id", &user.to_string())]),
        };
        let at = local(UNIX_EPOCH + Duration::from_millis(e.time), "UTC").strftime("%d/%m/%y %I:%M:%S %p");
        rows = rows.plain(if i > 0 { "\n\n" } else { "" }).bold(e.action.replace('_', " "));
        if !e.target.is_empty() {
            rows = rows.plain(" ").code(e.target.clone());
        }
        rows = rows.plain(format!(" ⟩ {}", e.result));
        rows = rows.note(facts([at.to_string(), who, format!("{:?}", e.surface)]));
    }
    let r = title.about(tr.get("tg_audit.about", &[])).plain("\n").blockquote(rows, entries.len() > OPEN);
    let plain = r.text();
    Ok(if plain.len() > INLINE { Rendered::new().document("audit_log.txt", plain.into_bytes()) } else { r })
}

#[cfg(test)]
mod tests {
    use rmlx_engine::core::CoreError;

    use super::audit;
    use crate::client::transport::Sent;
    use crate::dispatch::handler::HandlerError;
    use crate::testing::{Harness, OWNER, call};
    use crate::ui::render::Media;

    #[tokio::test]
    async fn the_owner_reads_the_log_and_a_sudo_users_try_is_logged() {
        let h = Harness::new("SUDO_USERS = [7]").await;
        let owner = h.actor(OWNER).await;
        h.ctx.core.audit(&owner, "shell", "echo hi", "exit 0").await;
        let refused = audit(h.ctx.clone(), call(&h, 7, "audit", "").await).await;
        assert!(matches!(refused, Err(HandlerError::Core(CoreError::Auth(_)))), "{refused:?}");

        audit(h.ctx.clone(), call(&h, OWNER, "audit", "").await).await.unwrap();
        let [Sent::Send { rendered, .. }] = &h.fake.take()[..] else { panic!() };
        insta::assert_snapshot!("audit_short", rendered);

        for n in 0..60 {
            h.ctx.core.audit(&owner, "shell", &format!("echo {}", "x".repeat(n)), "exit 0").await;
        }
        audit(h.ctx.clone(), call(&h, OWNER, "audit", "").await).await.unwrap();
        let [Sent::Send { rendered, .. }] = &h.fake.take()[..] else { panic!() };
        let Some(Media::Document { name, data }) = rendered.media() else { panic!() };
        assert_eq!(name, "audit_log.txt");
        assert_eq!(String::from_utf8_lossy(data).matches("shell").count(), 50);
    }
}
