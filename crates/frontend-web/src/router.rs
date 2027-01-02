//! `router`: every route module over one shared state, inside the server's layers.

use axum::Router;

use crate::state::Web;
use crate::{ai, api, auth, daemon, error, http, mcp, pages, player, select, stream};

pub fn router(web: Web) -> Router {
    let app = Router::new()
        .merge(pages::routes())
        .merge(auth::routes())
        .merge(api::routes())
        .merge(select::routes())
        .merge(stream::routes())
        .merge(player::routes())
        .merge(daemon::routes())
        .merge(ai::routes())
        .merge(mcp::routes())
        .fallback(error::not_found)
        .with_state(web.clone());
    http::layers(app, &web)
}

#[cfg(test)]
mod tests;
