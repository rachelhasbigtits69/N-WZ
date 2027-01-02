//! Completion message for several file hosts: `render` gives a button or an error line per host; `scrubbed` removes
//! secret values from host errors.

use rmlx_types::{OptionValue, Settings, Uploaded, UserId, settings};

use super::{Head, mirror};
use crate::dispatch::handler::Ctx;
use crate::ui::menu::grid;
use crate::ui::render::{Button, ButtonStyle, Rendered, Tr};

pub(super) fn render(tr: &Tr, head: &Head, up: &Uploaded, _show_cloud: bool, pm_sent: bool) -> Rendered {
    let word = tr.get("tg_done.finished", &[]);
    let r = head.finished(tr, &word, &word, mirror::rows(tr, up));
    let failed =
        up.failed.iter().map(|(host, error)| Rendered::new().bold(host.as_str()).plain("  ").plain(error.as_str()));
    let sent = pm_sent.then(|| tr.get("tg_done.links_sent", &[]).into());
    let r = failed.chain(sent).fold(r, Rendered::remark);
    grid(r, up.links.iter().map(|l| Button::url(&l.name, &l.url).styled(ButtonStyle::Success)).collect(), 2)
}

pub(super) async fn scrubbed(ctx: &Ctx, owner: UserId, up: &Uploaded) -> Uploaded {
    let Ok(own) = ctx.config.user(owner).await else { return up.clone() };
    let secrets: Vec<String> = settings()
        .iter()
        .filter(|spec| spec.secret)
        .filter_map(|spec| match own.get(&spec.key) {
            Some(OptionValue::Str(value)) if !value.is_empty() => Some(value),
            _ => None,
        })
        .collect();
    let mut up = up.clone();
    for (_, error) in &mut up.failed {
        for secret in &secrets {
            *error = error.replace(secret, "***");
        }
    }
    up
}
