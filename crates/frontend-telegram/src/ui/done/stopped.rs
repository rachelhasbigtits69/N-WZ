//! The message of a task that stopped, and the one that tells its owner in PM that it started. `render`: the task, then
//! the reason, cut to fit; an empty stage is a good end; `started`: with a link to the command.

use super::{Head, row};
use crate::ui::render::{Rendered, Tr};
use crate::ui::status::state;

const WHY: usize = 3000;

pub(super) fn render(tr: &Tr, head: &Head, stage: &str, why: String) -> Rendered {
    let why = if why.chars().count() > WHY { why.chars().take(WHY).chain(['…']).collect() } else { why };
    let word = tr.get(if stage.is_empty() { "tg_done.finished" } else { "tg_status.stopped.word" }, &[]);
    let during = (!stage.is_empty()).then(|| row(tr, "stage", state(tr, stage)));
    head.finished(tr, &word, &word, during.into_iter().collect()).remark(why)
}

pub(super) fn started(tr: &Tr, link: &str) -> Rendered {
    Rendered::title(tr.get("tg_done.started", &[])).note(Rendered::new().link(tr.get("tg_done.see_message", &[]), link))
}
