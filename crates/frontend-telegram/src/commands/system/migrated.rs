//! After a WZML-X import, `notify_migrated` sends the report to the owner once and deletes it, keeping the file if
//! sending fails.

use rmlx_types::{ChatRef, OptionValue, Settings};

use crate::dispatch::handler::{Ctx, HandlerError};
use crate::ui::render::Rendered;

const REPORT: &str = "migrate-report.txt";

pub async fn notify_migrated(ctx: &Ctx) -> Result<(), HandlerError> {
    let path = ctx.data.join(REPORT);
    let report = match tokio::fs::read(&path).await {
        Ok(report) => report,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.into()),
    };
    let Some(OptionValue::Int(owner)) = ctx.config.get("OWNER_ID") else { return Ok(()) };
    let owner = ChatRef { chat: owner, thread: None };
    ctx.transport.send(owner, None, &Rendered::new().document(REPORT, report)).await?;
    tokio::fs::remove_file(&path).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::notify_migrated;
    use crate::client::transport::Sent;
    use crate::testing::{Harness, OWNER};
    use crate::ui::render::Media;

    #[tokio::test]
    async fn the_report_reaches_the_owner_once() {
        let h = Harness::new("").await;
        std::fs::create_dir_all(&h.ctx.data).unwrap();
        std::fs::write(h.ctx.data.join("migrate-report.txt"), "WZML-X import").unwrap();
        notify_migrated(&h.ctx).await.unwrap();
        let [Sent::Send { at, reply_to: None, rendered }] = &h.fake.take()[..] else { panic!() };
        let Some(Media::Document { name, data }) = rendered.media() else { panic!() };
        assert_eq!(
            (at.chat.chat, name.as_str(), data.as_slice()),
            (OWNER, "migrate-report.txt", &b"WZML-X import"[..])
        );
        assert!(!h.ctx.data.join("migrate-report.txt").exists());
        notify_migrated(&h.ctx).await.unwrap();
        assert!(h.fake.take().is_empty(), "no report, nothing sent");
    }
}
