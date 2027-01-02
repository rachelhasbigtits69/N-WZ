//! Builds `/stream` replies as `Rendered`, so file names and links stay text. `Reply`: fixed parts, with `merged`,
//! `playlist`, `one` and `many` cases; `card`: the title, the name, short facts and the folded rest; `by`: who asked;
//! `deleted`: the delete reply; `share`: share URL.

use crate::client::transport::User;
use crate::commands::stream::{parts, source::Item};
use crate::ui::card::facts;
use crate::ui::format::{size, time};
use crate::ui::render::{Button, ButtonStyle, Rendered, Tr};

const MAX_BUTTONS: usize = 20;
const LABEL: usize = 32;

pub(super) struct Reply<'a> {
    pub tr: &'a Tr,
    pub sender: Option<&'a User>,
    pub base: String,
    pub dl: String,
    pub asked: usize,
    pub ttl: u64,
}

impl Reply<'_> {
    pub fn merged(&self, title: &str, total: u64, count: usize, runtime: u64, token: &str) -> Rendered {
        let watch = format!("{}/xstrm/{token}", self.base);
        let page = format!("{}/playlist/{token}", self.base);
        self.card("done_ready", title, facts([size(total), time(runtime), self.text("done_parts")]), Some(count), None)
            .row([self.main("play_all", &watch), self.url("parts", &page)])
            .row([self.url("share", &share(&watch))])
    }

    pub fn playlist(&self, title: &str, total: u64, count: usize, token: &str) -> Rendered {
        let page = format!("{}/playlist/{token}", self.base);
        self.card("done_playlist", title, size(total), Some(count), None)
            .row([self.main("open_playlist", &page), self.url("share", &share(&page))])
    }

    pub fn one(&self, item: &Item, token: &str) -> Rendered {
        let watch = format!("{}/xstrm/{token}", self.base);
        let direct = format!("{}/dl/{token}", self.dl);
        let length = if item.duration > 0 { time(item.duration) } else { String::new() };
        let more = (!item.playable()).then_some("done_download_only");
        let card = self.card("done_ready", &item.name, facts([size(item.size), length, item.mime.clone()]), None, more);
        if item.playable() {
            card.row([self.main("stream", &watch), self.url("download", &direct)])
                .row([self.url("share", &share(&watch))])
        } else {
            card.row([self.main("download", &direct), self.url("share", &share(&direct))])
        }
    }

    pub fn many(&self, minted: &[(String, Item)]) -> Rendered {
        let total: u64 = minted.iter().map(|(_, item)| item.size).sum();
        let title = minted.first().map_or("", |(_, item)| item.name.as_str());
        let (count, more) = (minted.len(), (minted.len() > MAX_BUTTONS).then_some("done_first_20"));
        let mut card = self.card("done_many", title, size(total), Some(count), more);
        for (token, item) in minted.iter().take(MAX_BUTTONS) {
            let name = parts::short(&item.name, LABEL);
            let direct = format!("{}/dl/{token}", self.dl);
            card = if item.playable() {
                card.row([Button::url(name, format!("{}/xstrm/{token}", self.base)), self.url("download", &direct)])
            } else {
                card.row([Button::url(self.tr.get("tg_stream.download_file", &[("name", &name)]), direct)])
            };
        }
        card
    }

    fn card(&self, title: &str, name: &str, short: String, count: Option<usize>, more: Option<&str>) -> Rendered {
        let name = if name.is_empty() { self.text("unnamed") } else { name.to_owned() };
        let mut rows = Vec::new();
        if let Some(count) = count {
            let of = [("count", &*count.to_string()), ("asked", &*self.asked.to_string())];
            rows.push((self.text("total_files"), self.tr.get("tg_stream.files_of", &of).into()));
        }
        if self.ttl > 0 {
            rows.push((self.text("expires_in"), time(self.ttl).into()));
        }
        rows.extend(self.sender.map(|sender| (self.text("by"), by(sender))));
        let card = Rendered::title(self.text(title)).plain("\n").code(name).note(short);
        let card = if let Some(more) = more { card.note(self.text(more)) } else { card };
        card.fields(rows)
    }

    fn main(&self, key: &str, url: &str) -> Button {
        self.url(key, url).styled(ButtonStyle::Primary)
    }

    fn url(&self, key: &str, url: &str) -> Button {
        Button::url(self.text(key), url)
    }

    fn text(&self, key: &str) -> String {
        self.tr.get(&format!("tg_stream.{key}"), &[])
    }
}

fn by(sender: &User) -> Rendered {
    Rendered::new().mention(sender.name.clone(), sender.id)
}

pub(super) fn deleted(tr: &Tr, sender: Option<&User>, title: &str, kind: &str, links: Option<usize>) -> Rendered {
    let t = |key: &str| tr.get(&format!("tg_stream.{key}"), &[]);
    let mut rows = vec![(t("type"), tr.get(kind, &[]).into())];
    if let Some(links) = links {
        rows.push((t("links_removed"), links.to_string().into()));
    }
    rows.extend(sender.map(|sender| (t("by"), by(sender))));
    let gone = t(if links.is_some() { "gone_playlist" } else { "gone_stream" });
    Rendered::title(gone).plain("\n").code(title).note(t("gone_note")).fields(rows)
}

fn share(link: &str) -> String {
    format!("https://t.me/share/url?url={link}")
}
