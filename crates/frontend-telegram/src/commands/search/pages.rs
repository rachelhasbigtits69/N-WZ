//! The Telegraph results pages, at most 300 hits, split by byte size. `pages`: builds all the pages; `heading`,
//! `entry`, `subs`, `name_line`, `facts`, `direct_link`: write heading and hit lines; `share`: magnet share link;
//! `http`: only `http` or `https` links become hrefs.

use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use rmlx_types::{Hit, QueryMode};

use crate::client::telegraph::{Node, br, link, tag, text};
use crate::ui::format::size;
use crate::ui::render::Tr;

pub(super) const LIMIT: usize = 300;
const PAGE_BYTES: usize = 39_000;
const QUOTE: &AsciiSet = &NON_ALPHANUMERIC.remove(b'_').remove(b'.').remove(b'-').remove(b'~').remove(b'/');

pub(super) fn pages(tr: &Tr, api: bool, mode: QueryMode, key: Option<&str>, hits: &[Hit]) -> Vec<Vec<Node>> {
    let mut all: Vec<Vec<Node>> = Vec::new();
    let mut page: Vec<Node> = Vec::new();
    let mut bytes = 0;
    for (n, hit) in hits.iter().take(LIMIT).enumerate() {
        if n == 0 {
            let heading = tag("h4", vec![text(heading(tr, mode, key))]);
            bytes += heading.to_string().len();
            page.push(heading);
        }
        let entry = entry(tr, api, hit);
        bytes += entry.iter().map(|node| node.to_string().len()).sum::<usize>();
        page.extend(entry);
        if bytes > PAGE_BYTES {
            all.push(std::mem::take(&mut page));
            bytes = 0;
        }
    }
    if !page.is_empty() {
        all.push(page);
    }
    all
}

fn heading(tr: &Tr, mode: QueryMode, key: Option<&str>) -> String {
    let key = key.unwrap_or_default();
    match mode {
        QueryMode::Recent => tr.get("tg_search.heading_recent", &[]),
        QueryMode::Trending => tr.get("tg_search.heading_trending", &[]),
        _ => tr.get("tg_search.heading_search", &[("key", key)]),
    }
}

fn entry(tr: &Tr, api: bool, hit: &Hit) -> Vec<Node> {
    if api && hit.extra.first().is_some_and(|(label, _)| label == "Quality") {
        return subs(tr, hit);
    }
    let size = match hit.extra.iter().find(|(label, _)| label == "Size") {
        Some((_, size)) => Some(size.clone()),
        None => hit.size.map(size),
    };
    let mut nodes = name_line(hit);
    let count = |n: Option<u32>| n.map(|n| n.to_string());
    nodes.extend(facts(tr, [("size", size), ("seeders", count(hit.seeders)), ("leechers", count(hit.leechers))]));
    if let Some(magnet) = &hit.magnet {
        nodes.push(share(tr, magnet));
    } else if let Some(direct) = http(&hit.link) {
        nodes.push(direct_link(tr, direct));
    }
    nodes.extend([br(), br()]);
    nodes
}

fn name_line(hit: &Hit) -> Vec<Node> {
    let name = text(hit.name.clone());
    let name = hit.page.as_deref().and_then(http).map_or(name.clone(), |page| link(page, vec![name]));
    vec![tag("b", vec![name]), br()]
}

fn facts(tr: &Tr, facts: [(&str, Option<String>); 3]) -> Vec<Node> {
    let mut nodes = Vec::new();
    for (key, value) in facts {
        let Some(value) = value.filter(|value| !value.is_empty()) else { continue };
        let gap = if nodes.is_empty() { "" } else { "  ·  " };
        nodes.push(text(format!("{gap}{} {value}", tr.get(&format!("tg_search.{key}"), &[]))));
    }
    if !nodes.is_empty() {
        nodes.push(br());
    }
    nodes
}

fn subs(tr: &Tr, hit: &Hit) -> Vec<Node> {
    let mut nodes = name_line(hit);
    let mut at = 0;
    while hit.extra.get(at).is_some_and(|(label, _)| label == "Quality") {
        let sub = |label: &str| {
            let pairs = hit.extra.get(at + 1..at + 3)?;
            pairs.iter().find(|(l, _)| l == label).map(|(_, v)| v.clone())
        };
        nodes.extend(facts(
            tr,
            [("quality", Some(hit.extra[at].1.clone())), ("type", sub("Type")), ("size", sub("Size"))],
        ));
        at += 3;
        if let Some((label, value)) = hit.extra.get(at).filter(|(l, _)| matches!(l.as_str(), "Torrent" | "Magnet")) {
            if label == "Magnet" {
                nodes.extend([share(tr, value), br()]);
            } else if let Some(direct) = http(value) {
                nodes.extend([direct_link(tr, direct), br()]);
            }
            at += 1;
        }
    }
    nodes.push(br());
    nodes
}

fn direct_link(tr: &Tr, url: &str) -> Node {
    link(url, vec![text(tr.get("tg_search.direct", &[]))])
}

fn share(tr: &Tr, magnet: &str) -> Node {
    let url = format!("https://t.me/share/url?url={}", utf8_percent_encode(magnet, QUOTE));
    link(&url, vec![text(tr.get("tg_search.share", &[]))])
}

fn http(link: &str) -> Option<&str> {
    (link.starts_with("http://") || link.starts_with("https://")).then_some(link)
}
