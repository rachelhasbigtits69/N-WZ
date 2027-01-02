//! Tests the site list, request URLs by mode and result mapping.

use std::sync::Arc;

use rmlx_types::{Hit, OptionValue, Query, QueryMode, Search, SearchKind, Settings, TaskError};

use crate::search::TorrentApi;
use crate::testing::serve_paths;

struct FakeSettings(String);

impl Settings for FakeSettings {
    fn get(&self, key: &str) -> Option<OptionValue> {
        match key {
            "SEARCH_API_LINK" => Some(OptionValue::Str(self.0.clone())),
            "ALLOW_PRIVATE_URLS" => Some(OptionValue::Bool(true)),
            _ => None,
        }
    }
}

fn query(site: Option<&str>, mode: QueryMode, limit: u32, text: &str) -> Query {
    Query { text: text.into(), kind: SearchKind::Torrent, site: site.map(str::to_owned), limit, mode }
}

#[tokio::test]
async fn sites_targets_and_hits_match_search_py() {
    let answer = r#"{"data":[
        {"name":"Ubuntu 24.04","url":"https://1337x.to/t/1","size":"1.2 GB","seeders":"12","leechers":3,
         "torrent":"https://1337x.to/dl/1.torrent"},
        {"name":"Ubuntu Pack","url":"https://1337x.to/t/2","torrents":[
            {"quality":"1080p","type":"web","size":"4.4 GB","torrent":"https://1337x.to/dl/2.torrent"},
            {"quality":"720p","type":"web","size":"2.1 GB","magnet":"magnet:?xt=urn:btih:2"}
        ]}
    ],"total":2}"#
        .to_owned();
    let server = serve_paths(vec![
        ("/api/v1/sites", r#"{"supported_sites":["1337x","piratebay"]}"#.to_owned()),
        ("/api/v1/search", answer),
        ("/api/v1/all/trending", r#"{"data":[],"total":0}"#.to_owned()),
        ("/api/v1/recent", r#"{"error":"x"}"#.to_owned()),
    ])
    .await;
    let api = TorrentApi::new(Arc::new(FakeSettings(server.url.clone())));

    assert_eq!(api.sites().await.unwrap(), ["1337x", "piratebay"]);
    assert_eq!(server.targets.lock().await[0], "/api/v1/sites");

    let hits = api.search(query(Some("1337x"), QueryMode::Search, 7, "ubuntu 24")).await.unwrap();
    assert_eq!(server.targets.lock().await[1], "/api/v1/search?site=1337x&query=ubuntu+24&limit=7");
    assert_eq!(
        hits,
        vec![
            Hit {
                name: "Ubuntu 24.04".into(),
                link: "https://1337x.to/dl/1.torrent".into(),
                page: Some("https://1337x.to/t/1".into()),
                seeders: Some(12),
                leechers: Some(3),
                extra: vec![("Size".into(), "1.2 GB".into())],
                ..Hit::default()
            },
            Hit {
                name: "Ubuntu Pack".into(),
                page: Some("https://1337x.to/t/2".into()),
                extra: vec![
                    ("Quality".into(), "1080p".into()),
                    ("Type".into(), "web".into()),
                    ("Size".into(), "4.4 GB".into()),
                    ("Torrent".into(), "https://1337x.to/dl/2.torrent".into()),
                    ("Quality".into(), "720p".into()),
                    ("Type".into(), "web".into()),
                    ("Size".into(), "2.1 GB".into()),
                    ("Magnet".into(), "magnet:?xt=urn:btih:2".into()),
                ],
                ..Hit::default()
            },
        ]
    );

    let hits = api.search(query(None, QueryMode::Trending, 0, "")).await.unwrap();
    assert_eq!(server.targets.lock().await[2], "/api/v1/all/trending");
    assert!(hits.is_empty());

    let Err(TaskError::Failed { key, args, .. }) = api.search(query(Some("1337x"), QueryMode::Recent, 1, "")).await
    else {
        unreachable!("an error answer fails the search")
    };
    assert_eq!(key, "dl_http.search_failed");
    assert_eq!(args, [("error".into(), "x".into())]);
}
