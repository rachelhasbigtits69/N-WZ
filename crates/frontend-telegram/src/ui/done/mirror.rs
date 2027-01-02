//! A mirror's completion message. `render`: for the PM or group copy, with the links as buttons; `rows`: what went up
//! and how many files.

use rmlx_types::{Content, LinkKind, Uploaded};

use super::{Head, row};
use crate::ui::menu::grid;
use crate::ui::render::{Button, ButtonStyle, Rendered, Tr};

pub(super) fn rows(tr: &Tr, up: &Uploaded) -> Vec<(String, Rendered)> {
    let (kind, folders) = match &up.content {
        Some(Content::Folder) => (tr.get("tg_done.folder", &[]), up.folder_count),
        Some(Content::Mime(mime)) => (mime.clone(), 0),
        None => (String::new(), 0),
    };
    let files = up.file_count.max(u32::from(matches!(up.content, Some(Content::Mime(_)))));
    let count = |key, n: u32| (n > 0).then(|| row(tr, key, n.to_string()));
    let kind = (!kind.is_empty()).then(|| row(tr, "type", kind));
    kind.into_iter().chain(count("count", files)).chain(count("subfolders", folders)).collect()
}

pub(super) fn render(tr: &Tr, head: &Head, up: &Uploaded, show_cloud: bool, pm_sent: bool) -> Rendered {
    let t = |key: &str| tr.get(&format!("tg_done.{key}"), &[]);
    let of = |kind: LinkKind, key: &str, style: ButtonStyle| {
        let label = t(key);
        up.links.iter().filter(move |l| l.kind == kind).map(move |l| Button::url(label.clone(), &l.url).styled(style))
    };
    let cloud = up.links.iter().find(|l| matches!(l.kind, LinkKind::Cloud | LinkKind::Mega));
    let mut buttons = Vec::new();
    if let Some(cloud) = cloud.filter(|_| show_cloud) {
        let label = t(if cloud.kind == LinkKind::Mega { "mega" } else { "cloud" });
        buttons.push(Button::url(label, &cloud.url).styled(ButtonStyle::Primary));
    }
    if cloud.is_some() {
        buttons.extend(of(LinkKind::Index, "index", ButtonStyle::Success));
        buttons.extend(of(LinkKind::View, "view", ButtonStyle::Default));
    }
    buttons.extend(of(LinkKind::Rclone, "rclone", ButtonStyle::Default));
    let mut rows = rows(tr, up);
    if let Some(path) = up.path.as_ref().filter(|_| cloud.is_none() || !show_cloud) {
        rows.push(row(tr, "path", Rendered::new().code(path.as_str())));
    }
    let word = t("finished");
    let r = head.finished(tr, &word, &word, rows);
    grid(if pm_sent { r.remark(t("links_sent")) } else { r }, buttons, 2)
}
