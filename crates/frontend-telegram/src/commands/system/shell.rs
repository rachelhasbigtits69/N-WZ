//! `/shell`: owner only, needs `ENABLE_SHELL`, never re-run on edit. `run`: executes with a timeout, killing on
//! expiry; `shell`: the command; `answer`: runs it, audit logs only how it ended, never command or output.

use std::process::ExitStatus;
use std::sync::Arc;
use std::time::Duration;

use rmlx_engine::core::FrontendOp;
use rmlx_tools::process::{self, Access, Run};
use rmlx_types::{Actor, OptionValue, Settings};
use tracing::info;

use crate::dispatch::handler::{Call, Ctx, Handled};
use crate::settings::suffix;
use crate::ui::render::{Rendered, Tr};

const TIMEOUT: Duration = Duration::from_secs(60);
const INLINE: usize = 3000;

async fn run(command: &str, timeout: Duration) -> std::io::Result<Option<(String, String, ExitStatus)>> {
    let (shell, flag) = if cfg!(windows) { ("cmd", "/C") } else { ("sh", "-c") };
    let passed = ["PATH", "HOME"].into_iter().filter_map(|key| Some((key.into(), std::env::var_os(key)?)));
    let run = Run {
        args: vec![flag.into(), command.into()],
        env: passed.collect(),
        stderr: usize::MAX,
        timeout: Some(timeout),
        access: Access::Owner,
        ..Run::new(shell, std::env::current_dir()?)
    };
    let mut out = Vec::new();
    match process::run(run, |line| out.push(line.to_owned())).await {
        Ok(finished) => {
            Ok(Some((out.join("\n").trim().to_owned(), finished.stderr.trim().to_owned(), finished.status)))
        }
        Err(process::Error::Timeout(_)) => Ok(None),
        Err(process::Error::Io(e)) => Err(e),
    }
}

pub fn shell(ctx: Arc<Ctx>, call: Call) -> Handled {
    Box::pin(async move {
        if call.message.edited {
            return Ok(());
        }
        ctx.core.allow(&call.actor, Some(call.message.at.chat), FrontendOp::Shell).await?;
        let rendered = answer(&ctx, &call.tr, &call.actor, call.args.trim()).await?;
        ctx.reply(&call.message, &rendered).await?;
        Ok(())
    })
}

async fn answer(ctx: &Ctx, tr: &Tr, actor: &Actor, command: &str) -> std::io::Result<Rendered> {
    let t = |key: &str| tr.get(&format!("shell.{key}"), &[]);
    if !matches!(ctx.config.get("ENABLE_SHELL"), Some(OptionValue::Bool(true))) {
        return Ok(Rendered::title(t("disabled")).note(t("disabled_note")));
    }
    if command.is_empty() {
        let example = format!("/shell{} df -h", suffix(ctx));
        return Ok(Rendered::title(t("title")).note(t("no_command")).example(example));
    }
    let ran = run(command, TIMEOUT).await;
    let ended = match &ran {
        Ok(Some((.., status))) => status.code().map_or_else(|| "killed".into(), |code| format!("exit {code}")),
        Ok(None) => "timeout".into(),
        Err(e) => format!("failed: {e}"),
    };
    ctx.core.audit(actor, "shell", command, &ended).await;
    let Some((out, err, status)) = ran? else {
        let title = tr.get("shell.timeout", &[("seconds", &TIMEOUT.as_secs().to_string())]);
        return Ok(Rendered::title(title).note(t("timeout_note")));
    };
    info!(%ended, "shell");
    let head = if status.success() { Rendered::title(t("done")) } else { Rendered::title(t("failed")).about(ended) };
    let (mut rendered, mut file) = (head.clone(), String::new());
    for (label, text) in [(t("stdout"), out), (t("stderr"), err)] {
        if !text.is_empty() {
            file.push_str(&format!("{label}\n{text}\n"));
            rendered = rendered.plain("\n\n").bold(label).plain("\n").pre(text, "");
        }
    }
    Ok(if file.is_empty() {
        head.note(t("no_reply"))
    } else if file.chars().count() > INLINE {
        head.document("shell_output.txt", file.into_bytes())
    } else {
        rendered
    })
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use rmlx_engine::core::CoreError;

    use super::{run, shell};
    use crate::client::transport::Sent;
    use crate::dispatch::handler::HandlerError;
    use crate::testing::call;
    use crate::testing::{Harness, OWNER};
    use crate::ui::render::Media;

    const ENABLED: &str = "ENABLE_SHELL = true";

    async fn replies(h: &Harness, from: i64, args: &str) -> Vec<Sent> {
        shell(h.ctx.clone(), call(h, from, "shell", args).await).await.unwrap();
        h.fake.take()
    }

    #[tokio::test]
    async fn a_sudo_user_is_refused() {
        let h = Harness::new(ENABLED).await;
        let owner = h.actor(OWNER).await;
        h.ctx.core.add_sudo(&owner, None, h.actor(7).await.user).await.unwrap();
        let refused = shell(h.ctx.clone(), call(&h, 7, "shell", "echo hi").await).await;
        assert!(matches!(refused, Err(HandlerError::Core(CoreError::Auth(_)))), "{refused:?}");
        assert!(h.fake.take().is_empty());
    }

    #[tokio::test]
    async fn the_owner_needs_enable_shell() {
        let h = Harness::new("ENABLE_SHELL = false").await;
        let [Sent::Send { rendered, .. }] = &replies(&h, OWNER, "echo hi").await[..] else { panic!() };
        insta::assert_snapshot!("shell_disabled", rendered);
    }

    #[tokio::test]
    async fn an_edit_runs_nothing() {
        let h = Harness::new(ENABLED).await;
        let mut c = call(&h, OWNER, "shell", "echo hi").await;
        c.message.edited = true;
        shell(h.ctx.clone(), c).await.unwrap();
        assert!(h.fake.take().is_empty());
    }

    #[tokio::test]
    async fn short_output_inline_and_long_output_as_a_file() {
        let h = Harness::new(ENABLED).await;
        let [Sent::Send { rendered, reply_to: Some(5), .. }] = &replies(&h, OWNER, "echo hi").await[..] else {
            panic!()
        };
        insta::assert_snapshot!("shell_inline", rendered);
        let owner = h.actor(OWNER).await;
        let log = h.ctx.core.audit_log(&owner, None, 1).await.unwrap();
        assert_eq!(
            (log[0].action.as_str(), log[0].target.as_str(), log[0].result.as_str()),
            ("shell", "echo hi", "exit 0")
        );
        let long = "x".repeat(3100);
        let [Sent::Send { rendered, .. }] = &replies(&h, OWNER, &format!("echo {long}")).await[..] else { panic!() };
        let Some(Media::Document { name, data }) = rendered.media() else { panic!() };
        assert_eq!(
            (name.as_str(), String::from_utf8_lossy(data)),
            ("shell_output.txt", format!("Output\n{long}\n").into())
        );
    }

    #[tokio::test]
    async fn a_command_past_its_timeout_is_killed() {
        let slow = if cfg!(windows) { "for /L %i in (0,0,1) do @rem" } else { "while :; do :; done" };
        let started = std::time::Instant::now();
        assert_eq!(run(slow, Duration::from_millis(300)).await.unwrap(), None);
        assert!(started.elapsed() < Duration::from_secs(10));
    }
}
