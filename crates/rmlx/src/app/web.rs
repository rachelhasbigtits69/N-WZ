//! The web panel's assembly in the binary. `Host`: the process's own parts; `Site`: `open` and `serve` it, a no-op
//! without the `web` feature; `bot_name`: the bot's name.

use std::path::Path;
use std::sync::Arc;

use rmlx_engine::core::Core;
use rmlx_engine::stats::Sampler;
use rmlx_telegram::pool::Pool;
use rmlx_types::Assistant;
use tokio_util::sync::CancellationToken;

use crate::providers::Streams;

pub struct Host<'a> {
    pub sampler: Arc<Sampler>,
    pub restart: CancellationToken,
    pub data: &'a Path,
}

#[cfg(feature = "web")]
pub struct Site {
    web: rmlx_frontend_web::state::Web,
    listener: Option<tokio::net::TcpListener>,
}

#[cfg(feature = "web")]
impl Site {
    pub async fn open(
        core: &Arc<Core>,
        streams: Streams,
        assistant: Option<Arc<dyn Assistant>>,
        pool: Option<&Pool>,
        host: Host<'_>,
    ) -> anyhow::Result<Self> {
        use anyhow::Context as _;

        let clock = Arc::new(rmlx_engine::clock::SystemClock);
        let mut web = rmlx_frontend_web::state::Web::new(Arc::clone(core), clock, &bot_name(pool).await);
        web.streamer = streams.streamer;
        web.probe = streams.probe;
        web.daemons = streams.daemons;
        web.assistant = assistant;
        web.host = rmlx_frontend_web::state::Host {
            sampler: Some(host.sampler),
            restart: host.restart,
            data: host.data.to_owned(),
            telegram: pool.is_some(),
        };
        let listener = rmlx_frontend_web::http::listen(&web).await.context("binding the web port")?;
        Ok(Self { web, listener })
    }

    pub async fn serve(self, stop: &CancellationToken) {
        let Some(listener) = self.listener else { return };
        let live = rmlx_frontend_web::http::Live::of(&self.web);
        let app = rmlx_frontend_web::router::router(self.web);
        if let Err(e) = rmlx_frontend_web::http::serve(app, live, listener, stop.clone()).await {
            tracing::error!(error = %e, "the web server stopped");
        }
    }
}

#[cfg(feature = "web")]
async fn bot_name(pool: Option<&Pool>) -> String {
    let Some(pool) = pool else { return String::new() };
    match pool.clients().bot.get_me().await {
        Ok(bot) => bot.first_name,
        Err(e) => {
            tracing::warn!(error = %e, "the bot's name wasn't read");
            String::new()
        }
    }
}

#[cfg(not(feature = "web"))]
pub struct Site;

#[cfg(not(feature = "web"))]
impl Site {
    pub async fn open(
        _: &Arc<Core>,
        streams: Streams,
        _: Option<Arc<dyn Assistant>>,
        _: Option<&Pool>,
        host: Host<'_>,
    ) -> anyhow::Result<Self> {
        let _ = (streams.streamer, streams.probe, streams.daemons, host.sampler, host.restart, host.data);
        Ok(Self)
    }

    pub async fn serve(self, _: &CancellationToken) {}
}
