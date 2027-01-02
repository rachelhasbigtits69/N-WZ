//! Download side of `tg-transfer`: a Telegram message's file, with one client or HyperDL. `TgDownloader`: implements
//! `Downloader`; `downloader`: builds it; `run`: picks client and method, starting over with one client when HyperDL
//! fails for any reason but a full disk; `mode`: `-bt`, `-ut`, `-hl` or `TRANSMISSION_MODE`; `failed`: error text. The
//! engine version string is checked against `Cargo.lock`.

mod duplicate;
mod fetch;
mod hyper;
mod media;
mod resolve;
#[cfg(test)]
mod testing;
#[cfg(test)]
mod tests;

use std::io::ErrorKind;
use std::sync::Arc;

use async_trait::async_trait;
use rmlx_telegram::lease::Loads;
use rmlx_telegram::pool::{Clients, Pool};
use rmlx_tools::Host;
use rmlx_types::{
    Accept, DownloadJob, Downloaded, Downloader, EngineHint, FileEntry, FileSet, OptionValue, Provider, Settings,
    Source, TaskCtx, TaskError, TgReaders, Transmission,
};
use tracing::warn;
use vaegram::enums::ChatType;
use vaegram::types::PeerRef;

use self::duplicate::Busy;
use self::fetch::Meter;
use self::hyper::Hyper;
use self::media::File;
use self::resolve::Reader;

pub(crate) const ENGINE: &str = "VaeGram v0.4.0";

#[derive(Debug)]
struct TgDownloader {
    pool: Option<Arc<Pool>>,
    busy: Busy,
    loads: Loads,
}

pub(crate) fn downloader(_host: &Host, telegram: Option<Arc<Pool>>, loads: Loads) -> Arc<dyn Downloader> {
    Arc::new(TgDownloader { pool: telegram, busy: Busy::default(), loads })
}

impl Provider for TgDownloader {
    fn id(&self) -> &str {
        "tg-transfer"
    }
}

#[async_trait]
impl Downloader for TgDownloader {
    fn accepts(&self, source: &Source, _: &EngineHint) -> Accept {
        if self.pool.is_some() && resolve::target(source).is_some() { Accept::Yes(1) } else { Accept::No }
    }

    async fn download(&self, job: &DownloadJob, ctx: &TaskCtx) -> Result<Downloaded, TaskError> {
        let (Some(pool), Some((chat, id))) = (&self.pool, resolve::target(&job.source)) else {
            return Err(TaskError::failed("registry.none_accepts", "no Telegram clients, or not a Telegram message"));
        };
        let (mut clients, mut readers, mut _own) = (pool.clients(), job.authority.telegram, None);
        if readers.own_session
            && let Some(sessions) = &ctx.sessions
            && let Some(session) = sessions.open(job.owner, ctx).await?
        {
            let own = pool.user_client(job.owner.0, session.expose()).await.map_err(|e| {
                let error = e.to_string();
                TaskError::with_args("dl_tg.no_access", &[("error", &error)], error.clone())
            })?;
            clients.user = Some(own.client().clone());
            readers.bot_session = true;
            _own = Some(own);
        }
        let run = self.run(job, ctx, clients, readers, chat, id);
        ctx.cancel.run_until_cancelled(run).await.unwrap_or(Err(TaskError::Cancelled))
    }
}

impl TgDownloader {
    async fn run(
        &self,
        job: &DownloadJob,
        ctx: &TaskCtx,
        clients: Clients,
        readers: TgReaders,
        chat: PeerRef,
        id: i32,
    ) -> Result<Downloaded, TaskError> {
        let (mut message, reader) = resolve::message(&clients, readers, &chat, id).await?;
        let mode = mode(job, &*ctx.settings);
        let hyper = Hyper::new(job, &*ctx.settings, &clients, &self.loads, mode);
        if hyper.is_none()
            && reader == Reader::Bot
            && mode != Transmission::Bot
            && matches!(message.chat.kind, ChatType::Supergroup | ChatType::Channel)
            && let Some(user) = resolve::user(&clients, readers)
            && let Ok(Some(found)) = resolve::read(user, &chat, id).await
        {
            message = found;
        }
        let file = File::of(&message, job.opts.name.as_deref())
            .ok_or_else(|| TaskError::failed("dl_tg.no_document", "the message holds no file"))?;
        let _held =
            self.busy.hold(&file.unique_id).ok_or_else(|| TaskError::failed("dl_tg.duplicate", &*file.unique_id))?;
        let engine = if hyper.is_some() { format!("{ENGINE} (HyperDL)") } else { ENGINE.to_owned() };
        ctx.progress.set_total(file.size);
        ctx.progress.update_detail(|d| {
            d.name.clone_from(&file.name);
            d.engine = engine;
        });
        let path = ctx.folder.join(&file.name);
        let meter = Meter::new(Arc::clone(&ctx.progress));
        let hyped = match &hyper {
            Some(hyper) if file.size > 0 => match hyper.download(&message, file.size, &path, &meter).await {
                Err(vaegram::Error::Io(error)) if error.kind() == ErrorKind::StorageFull => {
                    return Err(failed(error.into()));
                }
                Err(error) => {
                    warn!(%error, "HyperDL failed; using one client");
                    false
                }
                Ok(hyped) => hyped,
            },
            _ => false,
        };
        if !hyped {
            ctx.progress.set_done(0);
            ctx.progress.update_detail(|d| d.engine = ENGINE.to_owned());
            let meter = Meter::new(Arc::clone(&ctx.progress));
            tokio::fs::File::create(&path).await.map_err(|e| failed(e.into()))?;
            let end = if file.size == 0 { u64::MAX } else { file.size };
            fetch::range(&message, &path, 0..end, &meter, None).await.map_err(|stopped| failed(stopped.error))?;
        }
        let size = tokio::fs::metadata(&path).await.map_err(|e| failed(e.into()))?.len();
        let entry = FileEntry::new(file.name, size, file.kind);
        Ok(FileSet { files: vec![entry], source: Some(file.details), ..FileSet::default() }.into())
    }
}

fn mode(job: &DownloadJob, settings: &dyn Settings) -> Transmission {
    job.opts.transmission.unwrap_or_else(|| match settings.get("TRANSMISSION_MODE") {
        Some(OptionValue::Str(mode)) if mode == "bot" => Transmission::Bot,
        Some(OptionValue::Str(mode)) if mode == "user" => Transmission::User,
        _ => Transmission::Hybrid,
    })
}

fn failed(error: vaegram::Error) -> TaskError {
    let error = error.to_string();
    TaskError::with_args("dl_tg.failed", &[("error", &error)], error.clone())
}
