//! `/log`: sends the log file and, on request, its tail. `log_path`: where the log is; `log`: the command; `tail`:
//! last whole lines up to a size; `log_press`: the button press.

use std::path::PathBuf;
use std::sync::Arc;

use crate::dispatch::callback::Menu;
use crate::dispatch::handler::{Call, Ctx, Handled, Press};
use crate::ui::menu::{MENU_LIFE, button, close, close_button, send_menu};
use crate::ui::render::Rendered;

const LOG_TAIL: usize = 3500;
const LOG_NAME: &str = "rmlx.log";

fn log_path(ctx: &Ctx) -> PathBuf {
    ctx.data.join("logs").join(LOG_NAME)
}

pub fn log(ctx: Arc<Ctx>, call: Call) -> Handled {
    Box::pin(async move {
        let data = tokio::fs::read(log_path(&ctx)).await?;
        let disp = button(call.tr.get("log.disp", &[]), "log", "disp", "");
        let rendered =
            Rendered::new().row(disp.into_iter().chain(close_button(&call.tr, "log"))).document(LOG_NAME, data);
        send_menu(&ctx, &call, "log", Some(call.actor.user), &rendered).await?;
        Ok(())
    })
}

fn tail(log: &str) -> Vec<&str> {
    let mut total = 0;
    let mut lines: Vec<&str> = log
        .lines()
        .rev()
        .take_while(|line| {
            let more = total <= LOG_TAIL;
            total += line.chars().count() + 1;
            more
        })
        .collect();
    lines.reverse();
    lines
}

pub fn log_press(ctx: Arc<Ctx>, press: Press) -> Handled {
    Box::pin(async move {
        let tr = &press.tr;
        if press.data.action() != "disp" {
            ctx.transport.answer(press.callback.id, &Rendered::new(), false).await?;
            return close(&ctx, &press).await;
        }
        ctx.transport.answer(press.callback.id, &Rendered::from(tr.get("log.fetching", &[])), false).await?;
        let log = String::from_utf8_lossy(&tokio::fs::read(log_path(&ctx)).await?).into_owned();
        let lines = tail(&log);
        let count = lines.len().to_string();
        let rendered = Rendered::title(tr.get("log.showing", &[("lines", &count)]))
            .about(Rendered::new().code(LOG_NAME))
            .plain("\n")
            .blockquote(lines.join("\n"), true)
            .row(close_button(tr, "log"));
        let at = press.callback.message;
        let sent = ctx.transport.send(at.chat, Some(at.id), &rendered).await?;
        let menu = Menu { area: "log", owner: Some(press.actor.user), expires: ctx.clock.now() + MENU_LIFE };
        ctx.menus.open(sent.chat.chat, sent.id, menu);
        ctx.menus.close(at.chat.chat, at.id);
        ctx.transport.edit(at, &Rendered::new()).await?;
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::{log, log_press};
    use crate::client::transport::Sent;
    use crate::dispatch::callback::CallbackError;
    use crate::testing::{Harness, OWNER, call, press, run};
    use crate::ui::render::Rendered;

    #[tokio::test]
    async fn log_sends_the_file_and_only_its_caller_may_press() {
        let h = Harness::new("").await;
        let dir = h.ctx.data.join("logs");
        std::fs::create_dir_all(&dir).unwrap();
        let text: String = (1..=100)
            .map(|i| {
                format!(
                    "2026-12-06T10:00:00Z  INFO rmlx: line {i:03} {}
",
                    "x".repeat(30)
                )
            })
            .collect();
        std::fs::write(dir.join("rmlx.log"), &text).unwrap();
        let c = call(&h, OWNER, "log", "").await;
        log(h.ctx.clone(), c.clone()).await.unwrap();
        let [Sent::Send { at, reply_to: Some(5), rendered }] = &h.fake.take()[..] else { panic!() };
        let at = *at;
        insta::assert_snapshot!("system_log", rendered);
        assert_eq!(press(&h, 7, at, "log:disp").await.unwrap_err(), CallbackError::NotYours);

        run(&h.ctx, log_press, press(&h, OWNER, at, "log:disp").await.unwrap()).await;
        let [
            Sent::Answer { alert: false, .. },
            Sent::Send { at: disp, reply_to, rendered },
            Sent::Edit { message, rendered: bare },
        ] = &h.fake.take()[..]
        else {
            panic!()
        };
        assert_eq!((*reply_to, message, bare), (Some(at.id), &at, &Rendered::new()), "the file loses its buttons");
        insta::assert_snapshot!("system_log_disp", rendered);
        assert_eq!(press(&h, 7, *disp, "log:close").await.unwrap_err(), CallbackError::NotYours);
        run(&h.ctx, log_press, press(&h, OWNER, *disp, "log:close").await.unwrap()).await;
        assert_eq!(h.fake.take()[1..], [Sent::Delete(*disp), Sent::Delete(at)]);
    }
}
