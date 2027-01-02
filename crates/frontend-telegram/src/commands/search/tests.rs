//! Tests of `/search`'s screens and its results pages.

use std::sync::Arc;

use async_trait::async_trait;
use rmlx_engine::config::i18n::I18n;
use rmlx_engine::registry::Registry;
use rmlx_types::{Hit, OptionValue, Provider, Query, QueryMode, Search, SearchKind, Settings, TaskError};

use super::pages::pages;
use super::{head, search, search_press};
use crate::client::telegraph::Node;
use crate::client::transport::Sent;
use crate::dispatch::callback::CallbackError;
use crate::testing::{Harness, OWNER, call, press, run, sent};
use crate::ui::render::Tr;

const USER: i64 = 7;

struct Fake(&'static str, &'static [&'static str]);

impl Provider for Fake {
    fn id(&self) -> &str {
        self.0
    }
}

#[async_trait]
impl Search for Fake {
    fn kinds(&self) -> &[SearchKind] {
        &[SearchKind::Torrent]
    }

    async fn search(&self, _: Query) -> Result<Vec<Hit>, TaskError> {
        Ok(vec![
            Hit { name: "Dune".into(), link: "https://a.b/1".into(), ..Hit::default() },
            Hit { name: "Dune 2".into(), link: "https://a.b/2".into(), ..Hit::default() },
        ])
    }

    async fn sites(&self) -> Result<Vec<String>, TaskError> {
        Ok(self.1.iter().map(|site| (*site).to_owned()).collect())
    }
}

fn registry(api: bool, plugins: bool) -> Registry<dyn Search> {
    let mut search = Registry::new([]);
    if api {
        search.register(Arc::new(Fake("torrent-api", &["1337x", "piratebay"])) as Arc<dyn Search>);
    }
    if plugins {
        search.register(Arc::new(Fake("qbittorrent", &["nyaa"])) as Arc<dyn Search>);
    }
    search
}

#[tokio::test]
async fn every_first_screen_and_the_plugin_site_list() {
    let h = Harness::with_search("", registry(true, true)).await;
    search(Arc::clone(&h.ctx), call(&h, OWNER, "search", "dune").await).await.unwrap();
    let [first] = &h.fake.take()[..] else { panic!() };
    insta::assert_snapshot!("search_first_tool", sent(first).1);
    let at = *sent(first).0;

    let refused = press(&h, USER, at, "torser:plugin").await;
    assert!(matches!(refused, Err(CallbackError::NotYours)));
    run(&h.ctx, search_press, press(&h, OWNER, at, "torser:plugin").await.unwrap()).await;
    let [Sent::Answer { .. }, Sent::Edit { rendered, .. }] = &h.fake.take()[..] else { panic!() };
    insta::assert_snapshot!("search_sites_plugins", rendered);
    run(&h.ctx, search_press, press(&h, OWNER, at, "torser:back").await.unwrap()).await;
    let [Sent::Answer { .. }, Sent::Edit { rendered, .. }] = &h.fake.take()[..] else { panic!() };
    assert!(rendered.to_string().contains("torser:apisearch"), "Back leads to the first page: {rendered}");

    let h = Harness::with_search("", registry(true, false)).await;
    search(Arc::clone(&h.ctx), call(&h, OWNER, "search", "dune").await).await.unwrap();
    let [first] = &h.fake.take()[..] else { panic!() };
    insta::assert_snapshot!("search_first_api", sent(first).1);

    let h = Harness::with_search("", registry(false, true)).await;
    search(Arc::clone(&h.ctx), call(&h, OWNER, "search", "dune").await).await.unwrap();
    let [first] = &h.fake.take()[..] else { panic!() };
    insta::assert_snapshot!("search_first_plugins", sent(first).1);

    let h = Harness::with_search("", registry(true, true)).await;
    search(Arc::clone(&h.ctx), call(&h, OWNER, "search", "").await).await.unwrap();
    let [first] = &h.fake.take()[..] else { panic!() };
    insta::assert_snapshot!("search_first_nokey", sent(first).1);

    let h = Harness::with_search("", Registry::new([])).await;
    search(Arc::clone(&h.ctx), call(&h, OWNER, "search", "").await).await.unwrap();
    let [first] = &h.fake.take()[..] else { panic!() };
    insta::assert_snapshot!("search_first_neither", sent(first).1);
    insta::assert_snapshot!("search_found", head(&table(), "Torrents found: 12", "all", "plugin", Some("dune")));
}

#[tokio::test]
async fn all_sites_asks_every_search_plugin() {
    let mut plugins = registry(true, true);
    plugins.register(Arc::new(Fake("jackett", &["rarbg"])) as Arc<dyn Search>);
    let h = Harness::with_search("", plugins).await;
    search(Arc::clone(&h.ctx), call(&h, OWNER, "search", "dune").await).await.unwrap();
    let at = *sent(&h.fake.take()[0]).0;
    run(&h.ctx, search_press, press(&h, OWNER, at, "torser:plugin").await.unwrap()).await;
    let [Sent::Answer { .. }, Sent::Edit { rendered, .. }] = &h.fake.take()[..] else { panic!() };
    assert!(rendered.to_string().contains("torser:site:* all plugin"), "{rendered}");

    let owner = h.actor(OWNER).await;
    let query = Query { text: "dune".into(), kind: SearchKind::Torrent, site: None, limit: 0, mode: QueryMode::Search };
    let one = super::results::hits(&h.ctx, &owner, at.chat, "qbittorrent", query.clone()).await.unwrap();
    let all = super::results::hits(&h.ctx, &owner, at.chat, "*", query).await.unwrap();
    assert_eq!((one.len(), all.len()), (2, 4), "both plugins, and not the sites of the API");
}

struct En;

impl Settings for En {
    fn get(&self, _: &str) -> Option<OptionValue> {
        None
    }
}

fn table() -> Tr {
    Tr::new(Arc::new(I18n::embedded().unwrap()), &En)
}

#[tokio::test]
async fn the_results_pages_show_size_seeders_and_a_link() {
    let tr = table();
    let hits = [
        Hit {
            name: "Ubuntu <b>24</b>".into(),
            page: Some("https://x.test/u".into()),
            extra: vec![("Size".into(), "1.2 GB".into())],
            seeders: Some(12),
            leechers: Some(3),
            magnet: Some("magnet:?xt=urn:btih:abc&dn=Ubuntu 24".into()),
            ..Hit::default()
        },
        Hit {
            name: "Ubuntu <b>24</b>".into(),
            link: "https://y.test/t.torrent".into(),
            page: Some("https://y.test/p".into()),
            size: Some(1_572_864),
            seeders: Some(5),
            ..Hit::default()
        },
    ];
    let written = |api: bool| {
        let pages = serde_json::Value::from(pages(&tr, api, QueryMode::Search, Some("ubuntu"), &hits));
        serde_json::to_string_pretty(&sorted(pages)).unwrap()
    };
    insta::assert_snapshot!("search_pages_api", written(true));
    insta::assert_snapshot!("search_pages_plugin", written(false));

    let many: Vec<Hit> = (0..700).map(|n| Hit { name: format!("hit {n}"), ..hits[1].clone() }).collect();
    let out = pages(&tr, false, QueryMode::Search, Some("ubuntu"), &many);
    let flat = serde_json::to_string(&out).unwrap();
    assert_eq!(flat.matches("Seeders 5").count(), 300);
    let bytes = |page: &Vec<Node>| page.iter().map(|node| node.to_string().len()).sum::<usize>();
    let one = pages(&tr, false, QueryMode::Search, Some("ubuntu"), &hits[1..2]);
    let entry = bytes(&one[0]) - one[0][0].to_string().len();
    assert!(out.len() > 1);
    for page in &out {
        assert!(bytes(page) <= 39_000 + entry, "a page past 39 000 bytes and one entry");
    }
}

fn sorted(value: serde_json::Value) -> serde_json::Value {
    use serde_json::Value;
    match value {
        Value::Object(map) => {
            let mut pairs: Vec<_> = map.into_iter().collect();
            pairs.sort_by(|a, b| a.0.cmp(&b.0));
            Value::Object(pairs.into_iter().map(|(key, value)| (key, sorted(value))).collect())
        }
        Value::Array(items) => Value::Array(items.into_iter().map(sorted).collect()),
        other => other,
    }
}
