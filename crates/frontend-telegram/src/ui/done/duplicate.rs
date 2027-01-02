//! The `STOP_DUPLICATE` refusal with matches on a Telegraph page: `refuse` sends it, `pages` lays them out.

use rmlx_engine::core::tasks::TaskInfo;
use rmlx_types::{Link, LinkKind};
use tracing::warn;

use super::{notice, row};
use crate::client::telegraph::{Node, Telegraph, br, link, tag, text};
use crate::dispatch::handler::{Ctx, HandlerError};
use crate::ui::format::size;
use crate::ui::render::{Button, ButtonStyle, Tr};
use crate::ui::unfinished::safe;

const PAGE_BYTES: usize = 39_000;

pub(super) async fn refuse(
    ctx: &Ctx,
    telegraph: Option<&Telegraph>,
    task: &TaskInfo,
    tr: &Tr,
    links: &[Link],
) -> Result<(), HandlerError> {
    let count = links.iter().filter(|l| starts_match(l)).count().to_string();
    let mut view = None;
    let safe = task.origin.telegram().is_some_and(|(chat, _)| safe(ctx, chat.chat));
    if let Some(telegraph) = telegraph.filter(|_| !safe) {
        match telegraph.publish(&tr.get("tg_done.duplicate.title", &[]), &pages(tr, links)).await {
            Ok(path) => view = Some(format!("https://telegra.ph/{path}")),
            Err(error) => warn!(%error, "the duplicate list's page"),
        }
    }
    let t = |key: &str| tr.get(key, &[]);
    notice(ctx, task, |head| {
        let (word, status) = (t("tg_status.stopped.word"), t("tg_done.duplicate.title"));
        let r = head.finished(tr, &word, &status, vec![row(tr, "matches", count)]);
        match view {
            Some(url) => r.row([Button::url(t("tg_done.duplicate.view"), url).styled(ButtonStyle::Primary)]),
            None => r,
        }
    })
    .await
}

fn starts_match(link: &Link) -> bool {
    matches!(link.kind, LinkKind::Cloud | LinkKind::Mega)
}

fn pages(tr: &Tr, links: &[Link]) -> Vec<Vec<Node>> {
    let t = |key: &str| tr.get(&format!("tg_done.duplicate.{key}"), &[]);
    let name = links.first().map_or("", |l| l.name.as_str());
    let mut page = vec![tag("h4", vec![text(tr.get("tg_done.duplicate.heading", &[("name", name)]))])];
    let (mut pages, mut bytes) = (Vec::new(), 0);
    let mut rest = links;
    while let Some((first, tail)) = rest.split_first() {
        let end = tail.iter().position(starts_match).unwrap_or(tail.len());
        let (extra, next) = tail.split_at(end);
        rest = next;
        let detail = first.size.map_or_else(|| t("folder"), size);
        let mut entry = vec![
            tag("code", vec![text(first.name.as_str()), br(), text(detail)]),
            br(),
            tag("b", vec![link(&first.url, vec![text(t("drive"))])]),
        ];
        for (kind, label) in [(LinkKind::Index, "index"), (LinkKind::View, "view_link")] {
            for l in extra.iter().filter(|l| l.kind == kind) {
                entry.push(text(" "));
                entry.push(tag("b", vec![text("·  "), link(&l.url, vec![text(t(label))])]));
            }
        }
        entry.extend([br(), br()]);
        bytes += entry.iter().map(|n| n.to_string().len()).sum::<usize>();
        page.extend(entry);
        if bytes > PAGE_BYTES {
            pages.push(std::mem::take(&mut page));
            bytes = 0;
        }
    }
    if !page.is_empty() {
        pages.push(page);
    }
    pages
}

#[cfg(test)]
mod tests {
    use rmlx_types::{Link, LinkKind};

    use super::pages;
    use crate::ui::done::tests::tr;

    #[test]
    fn a_match_named_like_markup_is_a_text_node_and_many_matches_take_two_pages() {
        let tr = tr();
        let drive =
            |name: &str| Link { name: name.into(), url: "https://d/x".into(), kind: LinkKind::Cloud, size: None };
        let one = serde_json::to_string(&pages(&tr, &[drive("<script>")])).unwrap();
        assert!(one.contains(r#""children":["<script>",{"tag":"br"}"#), "{one}");
        let long = "x".repeat(800);
        assert_eq!(pages(&tr, &vec![drive(&long); 60]).len(), 2);
    }
}
