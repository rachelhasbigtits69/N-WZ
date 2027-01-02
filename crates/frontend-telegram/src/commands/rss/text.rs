//! Pieces of the `/rss` texts. `too_big`: filter over limits; `on`: On or Off; `rows`: a feed's link, command and
//! filters; `options`: what each option of a feed line does; `joined`: filter groups as the user writes them.

use rmlx_engine::core::rss::line;
use rmlx_store::RssFeed;

use crate::ui::render::{Rendered, Tr};

pub(crate) fn too_big(tr: &Tr, index: usize) -> String {
    tr.get(
        "tg_rss.too_big",
        &[
            ("index", &index.to_string()),
            ("groups", &line::MAX_GROUPS.to_string()),
            ("terms", &line::MAX_TERMS.to_string()),
            ("chars", &line::MAX_TERM.to_string()),
        ],
    )
}

pub(crate) fn on(tr: &Tr, on: bool) -> Rendered {
    Rendered::switched(tr.get(if on { "tg_rss.on" } else { "tg_rss.off" }, &[]), on)
}

pub(crate) fn rows(tr: &Tr, feed: &RssFeed) -> Vec<(String, Rendered)> {
    let code = |text: String| {
        if text.is_empty() { Rendered::from(tr.get("tg_rss.chat_unset", &[])) } else { Rendered::new().code(text) }
    };
    [
        ("link", code(feed.link.expose().to_owned())),
        ("command", code(feed.command.clone().unwrap_or_default())),
        ("include", code(joined(&feed.include))),
        ("exclude", code(joined(&feed.exclude))),
        ("sensitive", on(tr, feed.sensitive)),
    ]
    .map(|(key, value)| (tr.get(&format!("tg_rss.{key}"), &[]), value))
    .into()
}

pub(crate) fn options(tr: &Tr) -> [(&'static str, String); 6] {
    [("-c", "c"), ("-inf", "inf"), ("-exf", "exf"), ("-stv", "stv"), ("or", "or"), ("|", "and")]
        .map(|(shown, key)| (shown, tr.get(&format!("tg_rss.option.{key}"), &[])))
}

fn joined(groups: &[Vec<String>]) -> String {
    groups.iter().map(|group| group.join(" or ")).collect::<Vec<_>>().join("|")
}
