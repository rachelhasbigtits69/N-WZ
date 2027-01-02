//! Test fixture search plugin returning one torrent more than asked, or three without a limit, named after
//! the query.

use rmlx_plugin_api::search::{Guest, export_search};
use rmlx_plugin_api::types::{Error, Hit, Query, SearchKind};

struct Search;

impl Guest for Search {
    fn kinds() -> Vec<SearchKind> {
        vec![SearchKind::Torrent]
    }

    fn search(query: Query) -> Result<Vec<Hit>, Error> {
        let hit = |i| Hit {
            name: format!("{} {i}", query.text),
            link: format!("magnet:?xt=urn:btih:{i:040}"),
            size: None,
            seeders: Some(i),
        };
        let count = if query.limit == u32::MAX { 3 } else { query.limit + 1 };
        Ok((0..count).map(hit).collect())
    }
}

export_search!(Search);
