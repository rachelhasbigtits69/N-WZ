//! Tests that RSS, Atom and TorAPI bodies parse alike, with item bounds and garbage input.

use super::{Feed, Item, MAX_ITEMS, parse};

const RSS: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0">
<channel>
<title>Example Releases</title>
<item>
  <title>Ubuntu 24.04 ISO</title>
  <link>https://example.com/ubuntu</link>
  <description>Size: 1.5 GB</description>
  <enclosure url="https://example.com/ubuntu.torrent" type="application/x-bittorrent"/>
</item>
<item>
  <title>Debian 12 DVD</title>
  <link>https://example.com/debian</link>
  <description>Size: 700 MB</description>
  <enclosure url="https://example.com/debian.torrent"/>
</item>
<item>
  <title>Fedora 40</title>
  <link>https://example.com/fedora</link>
  <description>Size: 1.5 GiB</description>
  <enclosure url="https://example.com/fedora.torrent"/>
</item>
</channel>
</rss>"#;

const ATOM: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<feed xmlns="http://www.w3.org/2005/Atom">
<title>Atom Releases</title>
<entry>
  <title>Ubuntu 24.04 ISO</title>
  <link href="https://example.com/ubuntu"/>
  <link href="https://example.com/ubuntu.torrent"/>
  <summary>Size: 1.5 GB</summary>
</entry>
<entry>
  <title>Debian 12 DVD</title>
  <link href="https://example.com/debian"/>
  <link href="https://example.com/debian.torrent"/>
  <summary>Size: 700 MB</summary>
</entry>
<entry>
  <title>Fedora 40</title>
  <link href="https://example.com/fedora"/>
  <link href="https://example.com/fedora.torrent"/>
  <summary>Size: 1.5 GiB</summary>
</entry>
</feed>"#;

const TORAPI: &str = r#"[
  {"Name": "Ubuntu 24.04 ISO", "Url": "https://example.com/ubuntu", "Torrent": "https://example.com/ubuntu.torrent", "Size": "1.5 GB", "Id": "1"},
  {"Name": "Debian 12 DVD", "Url": "https://example.com/debian", "Torrent": "https://example.com/debian.torrent", "Size": "700 MB", "Id": "2"},
  {"Name": "Fedora 40", "Url": "https://example.com/fedora", "Torrent": "https://example.com/fedora.torrent", "Size": "1.5 GiB", "Id": "3"}
]"#;

fn items() -> Vec<Item> {
    [
        ("Ubuntu 24.04 ISO", "https://example.com/ubuntu.torrent", 1_610_612_736u64),
        ("Debian 12 DVD", "https://example.com/debian.torrent", 734_003_200),
        ("Fedora 40", "https://example.com/fedora.torrent", 1_610_612_736),
    ]
    .into_iter()
    .map(|(title, link, size)| Item { title: title.into(), link: link.into(), size })
    .collect()
}

#[test]
fn rss_atom_and_torapi_bodies_give_the_same_three_items() {
    let expected = items();

    let rss = parse(RSS);
    assert_eq!(rss.title, "Example Releases");
    assert_eq!(rss.items, expected);

    let atom = parse(ATOM);
    assert_eq!(atom.title, "Atom Releases");
    assert_eq!(atom.items, expected);

    let torapi = parse(TORAPI);
    assert_eq!(torapi.title, "TorAPI");
    assert_eq!(torapi.items, expected);
}

#[test]
fn items_stop_at_the_bound_and_garbage_gives_an_empty_feed() {
    let mut body = String::from(r#"<rss version="2.0"><channel><title>Spam</title>"#);
    for i in 0..600 {
        body.push_str(&format!("<item><title>t{i}</title><link>p{i}</link></item>"));
    }
    body.push_str("</channel></rss>");
    let feed = parse(&body);
    assert_eq!(feed.title, "Spam");
    assert_eq!(feed.items.len(), MAX_ITEMS);

    let garbage = parse("this is not a feed");
    assert_eq!(garbage, Feed { title: "Unknown".into(), items: Vec::new() });
}
