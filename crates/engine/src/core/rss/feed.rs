//! Parses feeds, TorAPI JSON or RSS/Atom, into bounded item lists. `parse`: never fails; `torapi`, `xml`: the two
//! formats, leaving DTDs and entities unexpanded; `size_in`, `get_size_bytes`: item sizes; `cut`: caps text fields
//! against hostile feeds.

use std::sync::LazyLock;

use fancy_regex::Regex;
use quick_xml::escape::unescape;
use quick_xml::events::{BytesStart, Event};
use quick_xml::{Reader, XmlVersion};
use serde_json::Value;

pub const MAX_ITEMS: usize = 500;

const MAX_FIELD: usize = 4096;

static SIZE: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"(?i)(\d+(\.\d+)?\s?(GB|MB|KB|GiB|MiB|KiB))").ok());

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub title: String,
    pub link: String,
    pub size: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Feed {
    pub title: String,
    pub items: Vec<Item>,
}

pub fn parse(body: &str) -> Feed {
    torapi(body).unwrap_or_else(|| xml(body))
}

fn torapi(body: &str) -> Option<Feed> {
    let value: Value = serde_json::from_str(body).ok()?;
    let entries = match &value {
        Value::Array(entries) => entries,
        Value::Object(map) => match map.get("data")? {
            Value::Array(entries) => entries,
            _ => return None,
        },
        _ => return None,
    };
    if entries.is_empty() {
        return None;
    }
    let mut items = Vec::new();
    for entry in entries {
        let field = |key: &str| entry.get(key).and_then(Value::as_str).unwrap_or_default();
        let torrent = field("Torrent");
        let item = Item {
            title: cut(field("Name")),
            link: cut(if torrent.is_empty() { field("Url") } else { torrent }),
            size: size_in(field("Size")),
        };
        if !item.title.is_empty() || !item.link.is_empty() {
            items.push(item);
        }
    }
    Some(Feed { title: "TorAPI".into(), items })
}

#[derive(Default)]
struct ItemBuf {
    title: String,
    summary: String,
    size: Option<u64>,
    links: Vec<String>,
}

enum Field {
    FeedTitle,
    ItemTitle,
    ItemLink,
    Summary,
    Size,
}

struct Parsing {
    feed: Feed,
    item: Option<ItemBuf>,
    text: String,
    field: Option<Field>,
    tag: Vec<u8>,
    in_feed: bool,
}

fn xml(body: &str) -> Feed {
    let mut parsing = Parsing {
        feed: Feed { title: "Unknown".into(), items: Vec::new() },
        item: None,
        text: String::new(),
        field: None,
        tag: Vec::new(),
        in_feed: false,
    };
    let mut reader = Reader::from_str(body);
    loop {
        match reader.read_event() {
            Ok(Event::Start(tag)) => parsing.start(&tag),
            Ok(Event::Empty(tag)) => parsing.empty(&tag),
            Ok(Event::End(tag)) => {
                parsing.end(tag.name().local_name().as_ref());
                if parsing.feed.items.len() >= MAX_ITEMS {
                    break;
                }
            }
            Ok(Event::Text(text)) => parsing.text(&text),
            Ok(Event::CData(text)) => parsing.cdata(&text),
            Ok(Event::GeneralRef(reference)) => parsing.reference(&reference),
            Ok(Event::Eof) | Err(_) => break,
            Ok(_) => {}
        }
    }
    parsing.feed
}

fn attribute(tag: &BytesStart<'_>, name: &[u8]) -> Option<String> {
    let attr = tag.try_get_attribute(name).ok()??;
    attr.normalized_value(XmlVersion::Explicit1_0).ok().map(|value| value.into_owned())
}

impl Parsing {
    fn start(&mut self, tag: &BytesStart<'_>) {
        match tag.name().local_name().as_ref() {
            b"channel" | b"feed" => self.in_feed = true,
            b"item" | b"entry" => self.item = Some(ItemBuf::default()),
            b"enclosure" => {
                self.link(tag, b"url");
            }
            b"link" => {
                if self.item.is_some() && !self.link(tag, b"href") {
                    self.open(tag, Field::ItemLink);
                }
            }
            b"title" => {
                if self.item.is_some() {
                    self.open(tag, Field::ItemTitle);
                } else if self.in_feed {
                    self.open(tag, Field::FeedTitle);
                }
            }
            b"description" | b"summary" | b"content" if self.item.is_some() => self.open(tag, Field::Summary),
            b"size" if self.item.is_some() => self.open(tag, Field::Size),
            _ => {}
        }
    }

    fn empty(&mut self, tag: &BytesStart<'_>) {
        match tag.name().local_name().as_ref() {
            b"enclosure" => {
                self.link(tag, b"url");
            }
            b"link" => {
                self.link(tag, b"href");
            }
            _ => {}
        }
    }

    fn link(&mut self, tag: &BytesStart<'_>, name: &[u8]) -> bool {
        let Some(value) = attribute(tag, name) else { return false };
        let link = cut(value.trim());
        if let Some(item) = &mut self.item
            && !link.is_empty()
        {
            item.links.push(link);
        }
        true
    }

    fn open(&mut self, tag: &BytesStart<'_>, field: Field) {
        self.text.clear();
        self.field = Some(field);
        self.tag.clear();
        self.tag.extend_from_slice(tag.name().local_name().as_ref());
    }

    fn end(&mut self, name: &[u8]) {
        if name == b"item" || name == b"entry" {
            if let Some(item) = self.item.take() {
                self.finish(item);
            }
            return;
        }
        if name == b"channel" || name == b"feed" {
            self.in_feed = false;
            return;
        }
        let Some(field) = self.field.take() else { return };
        if name != self.tag {
            self.field = Some(field);
            return;
        }
        match field {
            Field::FeedTitle => {
                let title = cut(&self.text);
                if !title.is_empty() {
                    self.feed.title = title;
                }
            }
            Field::ItemTitle => {
                if let Some(item) = &mut self.item {
                    item.title = cut(&self.text);
                }
            }
            Field::ItemLink => {
                let link = cut(self.text.trim());
                if let Some(item) = &mut self.item
                    && !link.is_empty()
                {
                    item.links.push(link);
                }
            }
            Field::Summary => {
                if let Some(item) = &mut self.item {
                    item.summary = cut(&self.text);
                }
            }
            Field::Size => {
                let digits = self.text.trim();
                if digits.bytes().all(|b| b.is_ascii_digit())
                    && let Ok(size) = digits.parse::<u64>()
                    && let Some(item) = &mut self.item
                {
                    item.size = Some(size);
                }
            }
        }
    }

    fn finish(&mut self, item: ItemBuf) {
        let link = item.links.get(1).or_else(|| item.links.first()).cloned().unwrap_or_default();
        if item.title.is_empty() && link.is_empty() {
            return;
        }
        let size = item.size.unwrap_or_else(|| size_in(&item.summary));
        self.feed.items.push(Item { title: item.title, link, size });
    }

    fn text(&mut self, text: &quick_xml::events::BytesText<'_>) {
        if self.field.is_none() {
            return;
        }
        let raw = String::from_utf8_lossy(text);
        match unescape(&raw) {
            Ok(unescaped) => self.text.push_str(&unescaped),
            Err(_) => self.text.push_str(&raw),
        }
    }

    fn cdata(&mut self, text: &quick_xml::events::BytesCData<'_>) {
        if self.field.is_some() {
            self.text.push_str(&String::from_utf8_lossy(text));
        }
    }

    fn reference(&mut self, name: &quick_xml::events::BytesRef<'_>) {
        if self.field.is_none() {
            return;
        }
        let name = String::from_utf8_lossy(name);
        match name.as_ref() {
            "amp" => self.text.push('&'),
            "lt" => self.text.push('<'),
            "gt" => self.text.push('>'),
            "quot" => self.text.push('"'),
            "apos" => self.text.push('\''),
            other => {
                let code = other.strip_prefix('#').map(|code| {
                    let (digits, radix) = code.strip_prefix('x').map_or((code, 10), |hex| (hex, 16));
                    u32::from_str_radix(digits, radix).ok().and_then(char::from_u32)
                });
                match code.flatten() {
                    Some(ch) => self.text.push(ch),
                    None => self.text.push_str(&format!("&{other};")),
                }
            }
        }
    }
}

fn cut(text: &str) -> String {
    if text.len() <= MAX_FIELD {
        return text.into();
    }
    let mut end = MAX_FIELD;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].into()
}

fn size_in(text: &str) -> u64 {
    let Some(regex) = SIZE.as_ref() else { return 0 };
    match regex.find(text) {
        Ok(Some(found)) => get_size_bytes(found.as_str()),
        _ => 0,
    }
}

fn get_size_bytes(size: &str) -> u64 {
    let size = size.to_ascii_lowercase();
    let Some((at, factor)) = [('k', 1024u64), ('m', 1_048_576), ('g', 1_073_741_824)]
        .into_iter()
        .find_map(|(unit, factor)| size.find(unit).map(|at| (at, factor)))
    else {
        return 0;
    };
    let number = size[..at].trim();
    let (whole, frac) = number.split_once('.').unwrap_or((number, ""));
    let whole: u64 = whole.parse().unwrap_or(0);
    let digits = frac.len().min(18);
    let frac: u64 = frac[..digits].parse().unwrap_or(0);
    whole.saturating_mul(factor).saturating_add(frac.saturating_mul(factor) / 10u64.pow(digits as u32))
}

#[cfg(test)]
mod tests;
