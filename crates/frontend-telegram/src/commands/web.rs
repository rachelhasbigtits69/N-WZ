//! `/weblogin`: sends a one-time sign-in link in PM, only inside a button so a link preview can't spend it.
//! `ask`: tells a person without web access what to ask for.

use std::sync::Arc;

use rmlx_engine::core::CoreError;

use crate::dispatch::handler::{Call, Ctx, Handled};
use crate::settings::suffix;
use crate::ui::render::{Button, ButtonStyle, Rendered, Tr, error};

pub(crate) fn ask(ctx: &Ctx, tr: &Tr, telegram: i64) -> String {
    tr.get("tg_web.not_personal", &[("id", &telegram.to_string()), ("suffix", &suffix(ctx))])
}

pub fn weblogin(ctx: Arc<Ctx>, call: Call) -> Handled {
    Box::pin(async move {
        let tr = &call.tr;
        let no = |why: &str| Rendered::title(tr.get("tg_web.no_link", &[])).note(why);
        if !call.message.private {
            ctx.reply(&call.message, &no(&tr.get("tg_web.pm_only", &[]))).await?;
            return Ok(());
        }
        let Some(base) = ctx.core.base_url() else {
            ctx.reply(&call.message, &no(&tr.get("tg_web.no_base", &[]))).await?;
            return Ok(());
        };
        let secure = base.starts_with("https://")
            || base.starts_with("http://localhost")
            || base.starts_with("http://127.0.0.1");
        if !secure {
            ctx.reply(&call.message, &no(&tr.get("tg_web.needs_https", &[]))).await?;
            return Ok(());
        }
        match ctx.core.web_login(&call.actor, Some(call.message.at.chat)).await {
            Ok(link) => {
                let url = format!("{}/login/{link}", base.trim_end_matches('/'));
                let open = Button::url(tr.get("tg_web.open", &[]), url).styled(ButtonStyle::Primary);
                let rendered = Rendered::title(tr.get("tg_web.link", &[])).note(tr.get("tg_web.once", &[])).row([open]);
                ctx.reply(&call.message, &rendered).await?;
            }
            Err(e) => {
                let rendered = match (&e, &call.message.sender) {
                    (CoreError::Refused(_), Some(sender)) => no(&ask(&ctx, tr, sender.id)),
                    _ => error(tr, &e),
                };
                ctx.reply(&call.message, &rendered).await?;
            }
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use rmlx_types::ChatRef;

    use super::weblogin;
    use crate::client::transport::Sent;
    use crate::testing::{Harness, OWNER, call};
    use crate::ui::render::Action;

    async fn pm(h: &Harness) -> crate::dispatch::handler::Call {
        let mut c = call(h, OWNER, "weblogin", "").await;
        c.message.at.chat = ChatRef { chat: OWNER, thread: None };
        c.message.private = true;
        h.fake.add_message(c.message.clone());
        c
    }

    #[tokio::test]
    async fn a_group_chat_is_pointed_to_the_pm() {
        let h = Harness::new("BASE_URL = \"https://rmlx.example\"").await;
        weblogin(h.ctx.clone(), call(&h, OWNER, "weblogin", "").await).await.expect("handled");
        let [Sent::Send { rendered, .. }] = &h.fake.take()[..] else { panic!("one reply") };
        assert_eq!(
            rendered.text(),
            "⧉ No sign-in link\nSend /weblogin in a private chat with the bot, so nobody else can use your link."
        );
        assert!(rendered.keyboard().is_empty(), "never a link in a group");
    }

    #[tokio::test]
    async fn a_pm_gets_one_link_button() {
        let h = Harness::new("BASE_URL = \"https://rmlx.example\"").await;
        weblogin(h.ctx.clone(), pm(&h).await).await.expect("handled");
        let [Sent::Send { rendered, .. }] = &h.fake.take()[..] else { panic!("one reply") };
        assert_eq!(rendered.text(), "⧉ Sign in to the web panel\nWorks once, for 5 minutes.");
        let Action::Url(url) = &rendered.keyboard()[0][0].action else { panic!("a URL button") };
        assert!(url.starts_with("https://rmlx.example/login/"), "{url}");
        assert!(!rendered.text().contains("https://"), "the link never enters the text");
    }
}
