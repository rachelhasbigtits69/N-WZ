//! `/search` over the search providers, under `DISABLE_SEARCH` and each provider's own switch. `search_sites`:
//! providers and their sites; `search`: the named or first matching provider, limited by `SEARCH_LIMIT`.

use rmlx_types::{Accept, Actor, ChatRef, Hit, OptionValue, Query, Search, SearchKind, Settings};

use super::{Core, CoreError};
use crate::access::gates::switches;

impl Core {
    pub async fn search_sites(
        &self,
        actor: &Actor,
        chat: Option<ChatRef>,
        kind: SearchKind,
    ) -> Result<Vec<(String, Vec<String>)>, CoreError> {
        self.check(actor, self.op("search")?, None, chat).await?;
        switches::command("search", &*self.config).map_err(CoreError::Refused)?;
        let mut sites = Vec::new();
        for provider in self.search.enabled() {
            if provider.kinds().contains(&kind)
                && switches::command(provider.id(), &*self.config).is_ok()
                && let Ok(list) = provider.sites().await
            {
                sites.push((provider.id().to_owned(), list));
            }
        }
        Ok(sites)
    }

    pub async fn search(
        &self,
        actor: &Actor,
        chat: Option<ChatRef>,
        provider: Option<&str>,
        query: Query,
    ) -> Result<Vec<Hit>, CoreError> {
        self.check(actor, self.op("search")?, None, chat).await?;
        switches::command("search", &*self.config).map_err(CoreError::Refused)?;
        let limit = match self.config.get("SEARCH_LIMIT") {
            Some(OptionValue::Int(limit)) => u32::try_from(limit.max(0)).unwrap_or(u32::MAX),
            _ => 0,
        };
        let query = Query { limit, ..query };
        let kind = query.kind;
        if let Some(name) = provider {
            switches::command(name, &*self.config).map_err(CoreError::Refused)?;
        }
        let takes = |s: &dyn Search| s.kinds().contains(&kind) && switches::command(s.id(), &*self.config).is_ok();
        let chosen = self
            .search
            .pick(provider, |s| if takes(s) { Accept::Yes(1) } else { Accept::No })
            .map_err(CoreError::Registry)?;
        chosen.search(query).await.map_err(CoreError::Upload)
    }
}
