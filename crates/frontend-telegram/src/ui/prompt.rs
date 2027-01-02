//! A task's prompts as buttons in its chat. `run`: shows each prompt from core events; `ask`: sends a choice or
//! confirmation, buttons dying with the prompt; `render`: option or Yes/No buttons; `button`: one callback;
//! `prompt_press`: answers from presses, the core checking who may answer.

pub mod select;
mod user;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use rmlx_engine::core::tasks::TaskInfo;
use rmlx_telegram::markup::escape;
use rmlx_types::{Answer, Event, Prompt, PromptId, TaskId};
use tokio::sync::broadcast::{Receiver, error::RecvError};
use tokio_util::sync::CancellationToken;
use tracing::warn;

use crate::client::transport::MessageRef;
use crate::dispatch::callback::{CallbackError, Data, Menu};
use crate::dispatch::handler::{Ctx, Handled, HandlerError, Press};
use crate::ui::format::time;
use crate::ui::passphrase;
use crate::ui::render::{Button, ButtonStyle, Rendered, Tr};

const MENU_LIFE: Duration = Duration::from_secs(86_400);

pub async fn run(ctx: &Arc<Ctx>, mut events: Receiver<Arc<Event>>, stop: &CancellationToken) {
    let (mut shown, mut asked) = (HashMap::<PromptId, MessageRef>::new(), HashSet::<TaskId>::new());
    loop {
        let event = tokio::select! {
            () = stop.cancelled() => return,
            event = events.recv() => match event {
                Ok(event) => event,
                Err(RecvError::Lagged(missed)) => {
                    warn!(missed, "prompt events missed");
                    continue;
                }
                Err(RecvError::Closed) => return,
            },
        };
        match &*event {
            Event::Prompt { task, id, prompt } => {
                let Some(task) = ctx.core.task(*task) else { continue };
                let again = if matches!(prompt, Prompt::SelectFiles(_)) {
                    asked.retain(|t| ctx.core.task(*t).is_some());
                    !asked.insert(task.id)
                } else {
                    false
                };
                if let Err(error) = ask(ctx, &task, *id, prompt, again, &mut shown).await {
                    warn!(%error, "a prompt wasn't sent");
                }
            }
            Event::UserPrompt { user, chat, id, prompt } => {
                user::show(ctx, *user, *chat, *id, prompt, &mut shown).await;
            }
            Event::PromptEnded { id, .. } | Event::UserPromptEnded { id, .. } => {
                if let Some(at) = shown.remove(id) {
                    ctx.menus.close(at.chat.chat, at.id);
                    if let Err(error) = ctx.transport.delete(at).await {
                        warn!(%error, "the selection message wasn't deleted");
                    }
                }
            }
            _ => {}
        }
    }
}

async fn ask(
    ctx: &Arc<Ctx>,
    task: &TaskInfo,
    id: PromptId,
    prompt: &Prompt,
    again: bool,
    shown: &mut HashMap<PromptId, MessageRef>,
) -> Result<(), HandlerError> {
    if let Prompt::Passphrase { key } = prompt {
        return passphrase::ask(ctx, task, id, key).await;
    }
    if let Prompt::SelectFiles(files) = prompt {
        return select::ask(ctx, task, id, files, again, shown).await;
    }
    let Some((chat, message)) = task.origin.telegram() else { return Ok(()) };
    let tr = ctx.tr(task.owner).await;
    let rendered = render(&tr, id, prompt);
    let at = ctx.transport.send(chat, Some(message), &rendered).await?;
    let owner = matches!(prompt, Prompt::Choose { .. }).then_some(task.owner);
    ctx.menus.open(at.chat.chat, at.id, Menu { area: "prompt", owner, expires: ctx.clock.now() + MENU_LIFE });
    if let Prompt::Choose { timeout: Some(timeout), .. } = prompt {
        let (ctx, timeout) = (Arc::clone(ctx), *timeout);
        let timed_out = Rendered::from(tr.get("tg_status.prompt.timed_out", &[]));
        drop(tokio::spawn(async move {
            tokio::time::sleep(timeout).await;
            if ctx.menus.close(at.chat.chat, at.id)
                && let Err(error) = ctx.transport.edit(at, &timed_out).await
            {
                warn!(%error, "the timed-out prompt wasn't edited");
            }
        }));
    }
    Ok(())
}

const FOOTER_COLUMNS: usize = 8;

fn button(text: impl Into<String>, action: &str, id: PromptId, value: usize) -> Option<Button> {
    Data::new("prompt", action, &format!("{}:{value}", id.0)).ok().map(|data| Button::callback(text, data))
}

#[must_use]
pub fn render(tr: &Tr, id: PromptId, prompt: &Prompt) -> Rendered {
    match prompt {
        Prompt::Choose { key, args, options, columns, footer, timeout } => {
            let left = timeout.map(|t| time(t.as_secs())).unwrap_or_default();
            let escaped: Vec<(&str, String)> = args.iter().map(|(k, v)| (k.as_str(), escape(v))).collect();
            let mut args: Vec<(&str, &str)> = escaped.iter().map(|(k, v)| (*k, v.as_str())).collect();
            args.push(("timeout", &left));
            let buttons: Vec<Button> = options
                .iter()
                .enumerate()
                .filter_map(|(n, option)| {
                    let button = button(option.clone(), "ch", id, n)?;
                    Some(match option.as_str() {
                        "Cancel" => button.styled(ButtonStyle::Danger),
                        "← Back" => button.styled(ButtonStyle::Primary),
                        _ => button,
                    })
                })
                .collect();
            let (grid, foot) = buttons.split_at(buttons.len().saturating_sub(usize::from(*footer)));
            let text = Rendered::read(&tr.get(key, &args));
            let rows = grid.chunks(usize::from(*columns).max(1)).chain(foot.chunks(FOOTER_COLUMNS));
            rows.fold(text, |r, row| r.row(row.to_vec()))
        }
        Prompt::Confirm { key, diff } => {
            let r = Rendered::from(tr.get(key, &[]));
            let r = match diff {
                Some(diff) => r.plain("\n").pre(diff.clone(), "diff"),
                None => r,
            };
            let yes = button(tr.get("tg_status.prompt.yes", &[]), "cf", id, 1).map(|b| b.chosen(true));
            let no = button(tr.get("tg_status.prompt.no", &[]), "cf", id, 0);
            r.row(yes.into_iter().chain(no))
        }
        Prompt::Passphrase { .. } => Rendered::new(),
        Prompt::SelectFiles(_) => Rendered::new(),
    }
}

pub fn prompt_press(ctx: Arc<Ctx>, press: Press) -> Handled {
    Box::pin(async move {
        let at = press.callback.message;
        let mut args = press.data.args().split(':').map(str::parse::<u64>);
        let (Some(Ok(id)), Some(Ok(value))) = (args.next(), args.next()) else {
            return Err(CallbackError::Malformed.into());
        };
        let answer = match press.data.action() {
            "cf" => Some(Answer::Confirmed(value == 1)),
            "px" => None,
            _ => Some(Answer::Chosen(usize::try_from(value).unwrap_or(usize::MAX))),
        };
        if let Some(answer) = answer {
            ctx.core.answer(&press.actor, Some(at.chat), PromptId(id), answer).await?;
        }
        ctx.menus.close(at.chat.chat, at.id);
        ctx.transport.answer(press.callback.id, &Rendered::new(), false).await?;
        if let Err(error) = ctx.transport.delete(at).await {
            warn!(%error, "the answered prompt wasn't deleted");
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::Arc;
    use std::time::Duration;

    use rmlx_types::{ChatRef, Prompt, PromptId};
    use tokio_util::sync::CancellationToken;

    use super::{ask, prompt_press, render, run};
    use crate::client::transport::{Callback, MessageRef, Sent, User};
    use crate::dispatch::handler::{HandlerError, Press};
    use crate::testing::{Harness, OWNER};
    use crate::testing::{harness, submit};
    use crate::ui::render::{Action, Rendered};

    const TOPIC: ChatRef = ChatRef { chat: -1_001_000_000_001, thread: Some(7) };

    async fn press(h: &Harness, from: i64, at: MessageRef, data: &str) -> Result<(), HandlerError> {
        let actor = h.actor(from).await;
        let user = User { id: from, name: "u".into(), username: None, ..User::default() };
        let callback = Callback { id: 9, from: user, message: at, data: data.into() };
        let data = h.ctx.menus.press(at.chat.chat, at.id, actor.user, data, h.ctx.clock.now())?;
        let tr = h.ctx.tr(actor.user).await;
        prompt_press(Arc::clone(&h.ctx), Press { actor, role: None, callback, data, tr }).await
    }

    async fn sent(h: &Harness) -> (MessageRef, Option<i64>, Rendered) {
        loop {
            if let Some(Sent::Send { at, reply_to, rendered }) =
                h.fake.take().into_iter().find(|s| matches!(s, Sent::Send { .. }))
            {
                return (at, reply_to, rendered);
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    #[tokio::test]
    async fn a_choice_resumes_the_task() {
        let h = harness("").await;
        let stop = CancellationToken::new();
        let running = tokio::spawn({
            let (ctx, stop) = (Arc::clone(&h.ctx), stop.clone());
            let events = ctx.core.events();
            async move { run(&ctx, events, &stop).await }
        });
        let owner = h.actor(OWNER).await;
        let id = submit(&h, owner, TOPIC, 5, "magnet:ask").await;
        let (at, reply_to, rendered) = sent(&h).await;
        assert_eq!((at.chat, reply_to), (TOPIC, Some(5)));
        let data: Vec<String> = rendered
            .keyboard()
            .iter()
            .flatten()
            .map(|b| match &b.action {
                Action::Callback(data) => data.to_string(),
                Action::Url(url) | Action::WebApp(url) => url.clone(),
            })
            .collect();
        assert!(press(&h, 555, at, &data[1]).await.is_err(), "a stranger is refused");
        press(&h, OWNER, at, &data[1]).await.unwrap();
        while h.ctx.core.task(id).is_some_and(|t| t.progress.detail.sub_name != "chose 1") {
            tokio::task::yield_now().await;
        }
        assert!(h.fake.take().iter().any(|s| matches!(s, Sent::Delete(m) if *m == at)), "the answered prompt goes");
        stop.cancel();
        running.await.unwrap();
    }

    #[tokio::test]
    async fn a_choice_is_the_owners_and_its_timeout_edits_it() {
        let h = harness("").await;
        let owner = h.actor(OWNER).await;
        let id = submit(&h, owner, TOPIC, 5, "magnet:ask").await;
        let task = h.ctx.core.task(id).unwrap();
        let timeout = Some(Duration::from_millis(50));
        let choose = Prompt::Choose {
            key: "tg_status.prompt.yes".into(),
            args: Vec::new(),
            options: vec!["a".into()],
            columns: 2,
            footer: 0,
            timeout,
        };
        ask(&h.ctx, &task, PromptId(99), &choose, false, &mut HashMap::new()).await.unwrap();
        let (at, ..) = sent(&h).await;
        let data = "prompt:ch:99:0";
        assert!(press(&h, 555, at, data).await.is_err(), "another user can't press");
        let edited = loop {
            if let Some(Sent::Edit { message, rendered }) =
                h.fake.take().into_iter().find(|s| matches!(s, Sent::Edit { .. }))
            {
                break (message, rendered);
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        };
        assert_eq!(edited.0, at);
        insta::assert_snapshot!("prompt_timed_out", edited.1);
    }

    #[tokio::test]
    async fn each_prompt() {
        let h = Harness::new("").await;
        let tr = h.ctx.tr(h.actor(OWNER).await.user).await;
        let choose = Prompt::choose("tg_status.prompt.yes", vec!["720p".into(), "1080p".into()]);
        insta::assert_snapshot!("prompt_choose", render(&tr, PromptId(4), &choose));
        let options = ["128", "192", "256", "320", "← Back", "Cancel"].map(String::from).to_vec();
        let wide = Prompt::Choose {
            key: "dl_ytdlp.quality.bitrate".into(),
            args: vec![("name".into(), "<1080p>".into())],
            options,
            columns: 3,
            footer: 2,
            timeout: None,
        };
        insta::assert_snapshot!("prompt_choose_three_columns", render(&tr, PromptId(4), &wide));
        let confirm = Prompt::Confirm { key: "tg_status.prompt.no".into(), diff: Some("- A = 1\n+ A = 2".into()) };
        insta::assert_snapshot!("prompt_confirm", render(&tr, PromptId(4), &confirm));
    }
}
