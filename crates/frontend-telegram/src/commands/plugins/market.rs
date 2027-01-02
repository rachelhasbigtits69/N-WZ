//! The marketplace views. `page`: six entries a page; `show_entry`: detail with Install; `title`: its name or id;
//! `refresh`: fetches the indexes past the cache.

use rmlx_types::{IndexEntry, Marketplace, OptionValue, Settings};

use super::{Viewer, answer, code, colour, dead, footer, key, keyed, marked, show};
use crate::dispatch::handler::{HandlerError, Press};
use crate::ui::render::{ButtonStyle, Rendered};

const PAGE: usize = 6;

pub(super) async fn page(v: &Viewer<'_>, page: usize) -> Result<Rendered, HandlerError> {
    let Marketplace { entries, problems } = v.market(false).await?;
    let total = entries.len();
    let pages = total.div_ceil(PAGE).max(1);
    let page = page.min(pages - 1);
    let installed = entries.iter().filter(|e| e.installed).count();
    let mut rows = vec![(v.t("available_count"), total.to_string())];
    if installed > 0 {
        rows.push((v.t("already_installed"), installed.to_string()));
    }
    let custom = match v.ctx.config.get("PLUGIN_INDEXES") {
        Some(OptionValue::List(urls)) => urls.len(),
        _ => 0,
    };
    if custom > 0 {
        rows.push((v.t("sources"), v.ta("sources_value", &[("count", &custom.to_string())])));
    }
    rows.extend(problems.into_iter().map(|why| (v.t("problem"), why)));
    let shown = entries.iter().skip(page * PAGE).take(PAGE);
    let keys = shown.map(|e| marked(title(e), e.installed, "show", &e.id));
    let r = Rendered::title(v.t("marketplace"));
    let r = if total == 0 { r.note(v.t("market_empty")) } else { r };
    let mut r = keyed(r.fields(rows), keys);
    if pages > 1 {
        let to = |text: String, page: usize| key(text, "mkt", &page.to_string());
        let here = to(format!("{}/{pages}", page + 1), page);
        let row = [to("←".into(), (page + pages - 1) % pages), here, to("→".into(), (page + 1) % pages)];
        r = r.row(row.into_iter().flatten());
    }
    Ok(footer(v, keyed(r, [key(v.t("refresh"), "refresh", "")]), "main", ""))
}

fn title(e: &IndexEntry) -> &str {
    if e.name.is_empty() { &e.id } else { &e.name }
}

pub(super) async fn show_entry(v: &Viewer<'_>, id: &str) -> Result<Rendered, HandlerError> {
    let entries = v.market(false).await?.entries;
    let Some(e) = entries.into_iter().find(|e| e.id == id) else { return Ok(dead(v, "entry_gone", "mkt", "0")) };
    let about = if e.description.is_empty() { v.t("no_description") } else { e.description.clone() };
    let mut rows = Vec::new();
    if e.installed
        && let Some(p) = v.list().await?.into_iter().find(|p| p.name == e.id)
    {
        rows.push((v.t("installed"), code(p.version)));
    }
    if !e.author.is_empty() {
        rows.push((v.t("author"), e.author.clone().into()));
    }
    if !e.tags.is_empty() {
        rows.push((v.t("tags"), e.tags.join(", ").into()));
    }
    let r = Rendered::title(title(&e)).about(code(e.version.as_str())).note(about).fields(rows);
    let install = if e.installed {
        marked(&v.t("installed"), true, "dup", id)
    } else {
        colour(key(v.t("install"), "get", id), ButtonStyle::Primary)
    };
    Ok(footer(v, keyed(r, [install]), "mkt", "0"))
}

pub(super) async fn refresh(v: &Viewer<'_>, press: &Press) -> Result<(), HandlerError> {
    answer(v, press, &v.t("refreshing"), false).await?;
    let _shown_below = v.market(true).await?;
    show(v, press, &page(v, 0).await?).await
}
