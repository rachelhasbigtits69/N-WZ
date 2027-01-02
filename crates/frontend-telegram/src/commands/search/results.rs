//! The search itself. `mode`: button method to query mode; `hits`: asks one provider, or every search plugin; `show`:
//! queries, editing errors into the menu; `finish`: publishes the results pages and shows what was found.

use rmlx_engine::core::CoreError;
use rmlx_types::{Actor, ChatRef, Hit, Query, QueryMode, SearchKind};
use tracing::warn;

use crate::client::telegraph::Node;
use crate::client::transport::MessageRef;
use crate::dispatch::handler::{Ctx, HandlerError, Press};
use crate::ui::render::{Button, ButtonStyle, Rendered, Tr};

use super::menu;
use super::pages::{LIMIT, pages};

fn mode(method: &str) -> QueryMode {
    match method {
        "apitrend" => QueryMode::Trending,
        "apirecent" => QueryMode::Recent,
        _ => QueryMode::Search,
    }
}

pub(super) async fn hits(
    ctx: &Ctx,
    actor: &Actor,
    chat: ChatRef,
    provider: &str,
    query: Query,
) -> Result<Vec<Hit>, CoreError> {
    if provider != menu::PLUGINS {
        return ctx.core.search(actor, Some(chat), Some(provider), query).await;
    }
    let (mut hits, mut failed) = (Vec::new(), None);
    for (id, _) in ctx.core.search_sites(actor, Some(chat), query.kind).await? {
        if id == menu::API {
            continue;
        }
        match ctx.core.search(actor, Some(chat), Some(&id), query.clone()).await {
            Ok(found) => hits.extend(found),
            Err(error) => {
                warn!(provider = %id, %error, "a search plugin gave no answer");
                failed = Some(error);
            }
        }
    }
    hits.sort_by_key(|hit| std::cmp::Reverse(hit.seeders));
    match failed {
        Some(error) if hits.is_empty() => Err(error),
        _ => Ok(hits),
    }
}

pub(super) async fn show(
    ctx: &Ctx,
    press: &Press,
    provider: &str,
    site: &str,
    method: &str,
    key: Option<&str>,
) -> Result<(), HandlerError> {
    let at = press.callback.message;
    let mode = mode(method);
    let query = Query {
        text: key.unwrap_or_default().to_owned(),
        kind: SearchKind::Torrent,
        site: (site != "all").then(|| site.to_owned()),
        limit: 0,
        mode,
    };
    let hits = match hits(ctx, &press.actor, at.chat, provider, query).await {
        Ok(hits) => hits,
        Err(error @ CoreError::Upload(_)) => {
            ctx.transport.edit(at, &crate::ui::render::error(&press.tr, &error)).await?;
            return Ok(());
        }
        Err(error) => return Err(error.into()),
    };
    let n = hits.len().min(LIMIT).to_string();
    let found = if hits.is_empty() { "tg_search.no_result" } else { "tg_search.found" };
    let found = super::head(&press.tr, &press.tr.get(found, &[("n", &n)]), site, method, key);
    let nodes = pages(&press.tr, provider == menu::API, mode, key, &hits);
    finish(ctx, &press.tr, at, found, &nodes).await
}

async fn finish(ctx: &Ctx, tr: &Tr, at: MessageRef, found: Rendered, nodes: &[Vec<Node>]) -> Result<(), HandlerError> {
    let t = |name: &str| tr.get(&format!("tg_search.{name}"), &[]);
    if nodes.is_empty() {
        ctx.transport.edit(at, &found.note(t("no_result_help"))).await?;
        return Ok(());
    }
    let Some(telegraph) = crate::ui::done::telegraph(ctx) else {
        ctx.transport.edit(at, &found).await?;
        return Ok(());
    };
    ctx.transport.edit(at, &Rendered::title(t("creating"))).await?;
    let rendered = match telegraph.publish(&t("title"), nodes).await {
        Ok(path) => {
            found.row([Button::url(t("view"), format!("https://telegra.ph/{path}")).styled(ButtonStyle::Primary)])
        }
        Err(error) => {
            warn!(%error, "the page of a torrent search");
            Rendered::title(t("no_page")).note(tr.get("tg.refused.other", &[]))
        }
    };
    ctx.transport.edit(at, &rendered).await?;
    Ok(())
}
