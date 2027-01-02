//! `/ask` and `AI_CHAT`; the model's text is shown markup-free so it can't make buttons, previews, `tg` deep links or
//! mentions. `ask`: handles the `/ask` question; `chat`: unclaimed private text to the assistant when the user enabled
//! AI; `on_for`: whether AI is on; `respond`, `rendered`: placeholder then plain answer; `defuse`: breaks mentions and
//! commands.

use std::future::Future;
use std::sync::Arc;

use rmlx_telegram::markup;
use rmlx_types::{Actor, Ask, Assistant, OptionValue, Origin, Reply, Role, Settings, Surface, UserId};
use tokio::task::JoinHandle;
use tracing::warn;

use crate::client::transport::{Message, MessageRef};
use crate::commands::drive::how;
use crate::dispatch::handler::{Call, Ctx, Handled};
use crate::ui::render::{Rendered, Tr};

pub const ASK: &str = "ask";

#[derive(Clone)]
pub struct Ai(pub Arc<dyn Assistant>);

impl std::fmt::Debug for Ai {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Ai")
    }
}

const MAX_CHARS: usize = 4000;

const BREAK: char = '\u{2060}';

pub fn ask(ctx: Arc<Ctx>, call: Call) -> Handled {
    Box::pin(async move {
        let message = &call.message;
        if ctx.assistant.is_none() {
            ctx.reply(message, &Rendered::title(call.tr.get("tg_ai.not_built", &[]))).await?;
            return Ok(());
        }
        let quoted = message.reply.as_deref().map(replied_text).filter(|t| !t.is_empty());
        if call.args.is_empty() && quoted.is_none() {
            ctx.reply(message, &how(&ctx, &call, "tg_ai")).await?;
            return Ok(());
        }
        let text = if call.args.is_empty() { call.tr.get("tg_ai.default_ask", &[]) } else { call.args.clone() };
        ask_assistant(&ctx, call.actor, message.at, text, quoted, call.tr.lang().to_owned()).await;
        Ok(())
    })
}

pub fn chat(ctx: &Arc<Ctx>, message: Message) -> Option<JoinHandle<()>> {
    let sender = message.sender.as_ref()?.id;
    if !message.private || message.text.is_empty() || message.text.starts_with('/') || ctx.assistant.is_none() {
        return None;
    }
    if !flag(&*ctx.config, "AI_CHAT") {
        return None;
    }
    let ctx = Arc::clone(ctx);
    Some(tokio::spawn(async move {
        let Ok(user) = ctx.core.identify(sender).await else { return };
        let actor = Actor { user, surface: Surface::Telegram };
        if !ctx.core.has_role(&actor, Some(message.at.chat), Role::User).await || !enabled(&ctx, user).await {
            return;
        }
        let lang = ctx.tr(user).await.lang().to_owned();
        ask_assistant(&ctx, actor, message.at, message.text, None, lang).await;
    }))
}

pub(crate) async fn on_for(ctx: &Ctx, user: UserId) -> bool {
    let provider = matches!(ctx.config.get("AI_PROVIDER"), Some(OptionValue::Str(p)) if !p.is_empty());
    ctx.assistant.is_some() && provider && enabled(ctx, user).await
}

async fn enabled(ctx: &Ctx, user: UserId) -> bool {
    ctx.config.user(user).await.is_ok_and(|s| flag(&s, "AI_ENABLED"))
}

fn flag(settings: &dyn Settings, key: &str) -> bool {
    settings.get(key) == Some(OptionValue::Bool(true))
}

fn replied_text(replied: &Message) -> String {
    if replied.text.is_empty() { replied.caption.clone().unwrap_or_default() } else { replied.text.clone() }
}

async fn ask_assistant(ctx: &Ctx, actor: Actor, at: MessageRef, text: String, quoted: Option<String>, lang: String) {
    let Some(Ai(assistant)) = &ctx.assistant else { return };
    let origin = Origin::Telegram { chat: at.chat, message: at.id };
    respond(ctx, at, async { assistant.ask(&actor, &origin, Ask { text, quoted, lang }).await }).await;
}

pub(crate) async fn respond(ctx: &Ctx, to: MessageRef, answer: impl Future<Output = Reply>) {
    let pending = match ctx.transport.send(to.chat, Some(to.id), &Rendered::from("…")).await {
        Ok(pending) => pending,
        Err(error) => return warn!(%error, "the AI's pending message wasn't sent"),
    };
    let rendered = rendered(&answer.await);
    let rendered = if rendered.text().trim().is_empty() {
        Rendered::from(Tr::new(Arc::clone(&ctx.i18n), &*ctx.config).get("tg_ai.empty", &[]))
    } else {
        rendered
    };
    if let Err(error) = ctx.transport.edit(pending, &rendered).await {
        warn!(%error, "the AI's answer wasn't shown");
    }
}

fn rendered(reply: &Reply) -> Rendered {
    let text: String = reply.text.chars().take(MAX_CHARS).collect();
    markup::read::<Rendered>(&defuse(&text)).without_preview()
}

pub(crate) fn defuse(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut before = ' ';
    for (i, c) in text.char_indices() {
        out.push(c);
        let slash = c == '/' && before.is_whitespace() && text[i + 1..].starts_with(|n: char| n.is_alphanumeric());
        let scheme = c == ':' && before.eq_ignore_ascii_case(&'g') && text[..i].to_ascii_lowercase().ends_with("tg");
        if c == '@' || slash || scheme {
            out.push(BREAK);
        }
        before = c;
    }
    out
}

#[cfg(test)]
mod tests;
