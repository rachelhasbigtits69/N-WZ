//! `/ping`: replies, then edits in the round-trip time. `card`: the one line of both messages.

use std::sync::Arc;

use crate::dispatch::handler::{Call, Ctx, Handled};
use crate::ui::render::{Rendered, Tr};

fn card(tr: &Tr, title: &str, about: String) -> Rendered {
    Rendered::title(tr.get(&format!("ping.{title}"), &[])).about(about)
}

pub fn ping(ctx: Arc<Ctx>, call: Call) -> Handled {
    Box::pin(async move {
        let start = ctx.clock.now();
        let sent = ctx.reply(&call.message, &card(&call.tr, "title", call.tr.get("ping.starting", &[]))).await?;
        let ms = ctx.clock.now().duration_since(start).unwrap_or_default().as_millis().to_string();
        ctx.transport.edit(sent, &card(&call.tr, "pong", call.tr.get("ping.ms", &[("ms", &ms)]))).await?;
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::ping;
    use crate::client::transport::Sent;
    use crate::testing::{Harness, OWNER, call};

    #[tokio::test]
    async fn ping_edits_in_the_round_trip() {
        let h = Harness::new("").await;
        ping(h.ctx.clone(), call(&h, OWNER, "ping", "").await).await.unwrap();
        let [Sent::Send { at, rendered: starting, .. }, Sent::Edit { message, rendered: pong }] = &h.fake.take()[..]
        else {
            panic!()
        };
        assert_eq!((at, starting.text().as_str()), (message, "⧉ Ping ⟩ checking…"));
        insta::assert_snapshot!("system_ping", pong);
    }
}
