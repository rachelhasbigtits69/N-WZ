//! The player and playlist pages with their routes for tracks, subtitles, poster, m3u, playlist and merge.

use axum::Router;
use axum::routing::get;

use crate::state::Web;

pub(crate) mod cache;
mod lists;
mod m3u;
mod page;
mod playlist;
mod poster;
mod subs;
mod tracks;
mod trims;

pub(crate) use lists::merge_meta;

#[cfg(test)]
mod tests;

pub fn routes() -> Router<Web> {
    Router::new()
        .route("/api/tracks/{token}", get(tracks::tracks))
        .route("/subs/{token}/{track}", get(subs::subs))
        .route("/poster/{token}", get(poster::poster))
        .route("/m3u/{token}", get(m3u::m3u))
        .route("/api/playlist/{token}", get(lists::playlist))
        .route("/api/merge/{token}", get(lists::merge))
        .route("/xstrm/{token}", get(page::xstrm))
        .route("/playlist/{token}", get(page::playlist))
}
