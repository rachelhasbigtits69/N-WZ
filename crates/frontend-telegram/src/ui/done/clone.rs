//! Telegram clone completion message: `render` with counts, and ready commands for the messages that can't be copied;
//! `restricted_runs`: merges ids into ranges.

use rmlx_types::Uploaded;

use super::Head;
use crate::ui::render::{Button, ButtonStyle, Rendered, Tr};

pub(super) fn render(tr: &Tr, head: &Head, up: &Uploaded, show_cloud: bool, pm_sent: bool) -> Rendered {
    let Some(stats) = &up.clone else {
        return super::mirror::render(tr, head, up, show_cloud, pm_sent);
    };
    let t = |key: &str, args: &[(&str, &str)]| tr.get(&format!("tg_clone.{key}"), args);
    let counted = |key: &str, count: &dyn ToString| t(key, &[("count", &count.to_string())]);
    let (copied, asked) = (stats.copied.to_string(), stats.asked.to_string());
    let mut rows = vec![(t("copied", &[]), t("done_copied", &[("done", &copied), ("total", &asked)]).into())];
    let left = [
        ("sent_to", stats.destinations),
        ("done_filtered", stats.filtered),
        ("done_failed", stats.failed),
        ("done_skipped", stats.skipped_chats),
    ];
    rows.extend(left.into_iter().filter(|(_, n)| *n != 0).map(|(key, n)| (t(key, &[]), n.to_string().into())));
    let word = tr.get(if stats.copied > 0 { "tg_done.finished" } else { "tg_status.stopped.word" }, &[]);
    let status = if stats.copied > 0 { word.clone() } else { t("done_nothing", &[]) };
    let mut r = head.finished(tr, &word, &status, rows);
    if !stats.restricted.is_empty() {
        let (runs, total) = restricted_runs(&stats.restricted);
        r = r.remark(counted("done_restricted_note", &stats.restricted.len()));
        for (lo, hi) in runs {
            let span = if lo == hi { lo.to_string() } else { format!("{lo}-{hi}") };
            r = r.plain("\n").code(format!("/leech{} {}/{span}", tr.suffix(), stats.base));
        }
        if total > 3 {
            r = r.note(counted("done_more_ranges", &(total - 3)));
        }
    }
    let view = up.links.first();
    r.row(view.map(|link| Button::url(t("done_view", &[]), &link.url).styled(ButtonStyle::Success)))
}

fn restricted_runs(ids: &[i64]) -> (Vec<(i64, i64)>, usize) {
    let mut ordered = ids.to_vec();
    ordered.sort_unstable();
    ordered.dedup();
    let mut runs: Vec<(i64, i64)> = Vec::new();
    for one in ordered {
        match runs.last_mut() {
            Some(run) if one == run.1 + 1 => run.1 = one,
            _ => runs.push((one, one)),
        }
    }
    let total = runs.len();
    (runs.into_iter().take(3).collect(), total)
}
