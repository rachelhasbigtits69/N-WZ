//! Contract suite for `Search`. `search_contract!`: listed kinds and hit limit; `FakeSearch`: returns hits named after
//! the query and records queries.

use std::sync::{Mutex, PoisonError};

use async_trait::async_trait;
use rmlx_types::{Hit, Provider, Query, Search, SearchKind, TaskError};

use crate::fake::Flaw;
use crate::{Check, Env};

#[macro_export]
macro_rules! search_contract {
    ($new:expr, $query:expr) => {
        $crate::__contract!(search_contract, transfer::search, $new, $query; lists_its_kind, at_most_the_hits_asked);
    };
}

pub async fn lists_its_kind(s: &dyn Search, _: &Env, query: &Query) -> Check {
    if s.kinds().contains(&query.kind) {
        return Ok(());
    }
    Err(format!("{} does not list {:?}, the kind its suite runs on", s.id(), query.kind))
}

pub async fn at_most_the_hits_asked(s: &dyn Search, _: &Env, query: &Query) -> Check {
    let hits = s.search(query.clone()).await.map_err(|e| e.to_string())?;
    if hits.len() > query.limit as usize {
        return Err(format!("asked for {} hits, got {}", query.limit, hits.len()));
    }
    Ok(())
}

#[derive(Debug, Default)]
pub struct FakeSearch {
    flaw: Flaw,
    pub kinds: Vec<SearchKind>,
    pub sites: Vec<String>,
    pub seen: Mutex<Vec<Query>>,
}

impl FakeSearch {
    #[must_use]
    pub fn new(kinds: Vec<SearchKind>, sites: Vec<String>) -> Self {
        Self { kinds, sites, ..Default::default() }
    }
}

impl Provider for FakeSearch {
    fn id(&self) -> &str {
        "fake-search"
    }
}

#[async_trait]
impl Search for FakeSearch {
    fn kinds(&self) -> &[SearchKind] {
        const EVERY: &[SearchKind] = &[SearchKind::Torrent, SearchKind::Nzb, SearchKind::Drive];
        if self.flaw == Flaw::RefusesInput {
            &[]
        } else if self.kinds.is_empty() {
            EVERY
        } else {
            &self.kinds
        }
    }

    async fn sites(&self) -> Result<Vec<String>, TaskError> {
        Ok(self.sites.clone())
    }

    async fn search(&self, query: Query) -> Result<Vec<Hit>, TaskError> {
        self.seen.lock().unwrap_or_else(PoisonError::into_inner).push(query.clone());
        let count = query.limit + u32::from(self.flaw == Flaw::OverLimit);
        let hit = |i| Hit { name: format!("{} {i}", query.text), link: format!("fake://{i}"), ..Hit::default() };
        Ok((0..count).map(hit).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rmlx_types::QueryMode;

    #[tokio::test]
    async fn the_suite_catches_each_broken_search() {
        let env = Env::start().await.unwrap();
        let query =
            Query { text: "ubuntu".into(), kind: SearchKind::Torrent, site: None, limit: 5, mode: QueryMode::Search };
        let caught =
            at_most_the_hits_asked(&FakeSearch { flaw: Flaw::OverLimit, ..Default::default() }, &env, &query).await;
        assert_eq!(caught.unwrap_err(), "asked for 5 hits, got 6");
        let picky = lists_its_kind(&FakeSearch { flaw: Flaw::RefusesInput, ..Default::default() }, &env, &query).await;
        assert!(picky.unwrap_err().contains("does not list"));
    }
}
