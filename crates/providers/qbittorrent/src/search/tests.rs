//! Tests that the owner's search plugins are installed once and searched by site.

use std::sync::Arc;
use std::time::Duration;

use rmlx_types::{Hit, OptionValue, Query, QueryMode, Search, SearchKind, Settings};
use serde_json::json;

use crate::Qbit;
use crate::testing::Fake;

struct Plugins(Vec<String>);

impl Settings for Plugins {
    fn get(&self, key: &str) -> Option<OptionValue> {
        (key == "SEARCH_PLUGINS")
            .then(|| OptionValue::List(self.0.iter().map(|u| OptionValue::Str(u.clone())).collect()))
    }
}

fn with_plugins(fake: &Fake, urls: &[&str]) -> Qbit {
    Qbit::fixed(fake.port, Duration::from_millis(10), Arc::new(Plugins(urls.iter().map(|u| (*u).to_owned()).collect())))
}

fn field(form: &str, name: &str) -> Option<String> {
    url::form_urlencoded::parse(form.as_bytes()).find(|(k, _)| k == name).map(|(_, v)| v.into_owned())
}

fn count(fake: &Fake, path: &str) -> usize {
    fake.requests().iter().filter(|r| r.path.ends_with(path)).count()
}

#[tokio::test]
async fn the_owners_plugins_are_installed_once_and_searched_by_site() {
    let fake = Fake::start();
    let qbit = with_plugins(
        &fake,
        &["https://x.test/p/piratebay.py", "https://x.test/p/nyaa.py", "ftp://x.test/evil.py", "file:///etc/passwd"],
    );

    assert_eq!(qbit.sites().await.unwrap(), ["piratebay", "nyaa"]);
    let install = fake.called("search/installPlugin").await;
    assert_eq!(field(&install, "sources").as_deref(), Some("https://x.test/p/piratebay.py|https://x.test/p/nyaa.py"));
    assert_eq!(qbit.sites().await.unwrap(), ["piratebay", "nyaa"]);
    assert_eq!(count(&fake, "search/installPlugin"), 1, "installed again");

    fake.found(vec![
        json!({"descrLink": "https://nyaa.test/view/1", "fileName": "ubuntu.iso", "fileSize": 100,
            "fileUrl": "magnet:?xt=urn:btih:1", "nbLeechers": 2, "nbSeeders": 3, "siteUrl": "https://nyaa.test"}),
        json!({"descrLink": "", "fileName": "ubuntu.torrent", "fileSize": -1,
            "fileUrl": "https://x.test/t/ubuntu.torrent", "nbLeechers": -1, "nbSeeders": -1, "siteUrl": "https://x.test"}),
    ]);
    let query = Query {
        text: "ubuntu".into(),
        site: Some("nyaa".into()),
        kind: SearchKind::Torrent,
        mode: QueryMode::Search,
        limit: 0,
    };
    assert_eq!(
        qbit.search(query).await.unwrap(),
        vec![
            Hit {
                name: "ubuntu.iso".into(),
                link: "magnet:?xt=urn:btih:1".into(),
                size: Some(100),
                seeders: Some(3),
                leechers: Some(2),
                page: Some("https://nyaa.test/view/1".into()),
                magnet: Some("magnet:?xt=urn:btih:1".into()),
                extra: vec![]
            },
            Hit {
                name: "ubuntu.torrent".into(),
                link: "https://x.test/t/ubuntu.torrent".into(),
                size: None,
                seeders: None,
                leechers: None,
                page: None,
                magnet: None,
                extra: vec![]
            },
        ]
    );
    let start = fake.called("search/start").await;
    assert_eq!(
        (
            field(&start, "pattern").as_deref(),
            field(&start, "plugins").as_deref(),
            field(&start, "category").as_deref()
        ),
        (Some("ubuntu"), Some("nyaa"), Some("all"))
    );
    assert_eq!(field(&fake.called("search/results").await, "limit").as_deref(), Some("300"));
    assert_eq!(field(&fake.called("search/delete").await, "id").as_deref(), Some("1"));

    let empty = Fake::start();
    let none = with_plugins(&empty, &[]);
    assert!(none.sites().await.is_err());
    assert!(empty.requests().is_empty(), "a refused sites() reaches no daemon");
}
