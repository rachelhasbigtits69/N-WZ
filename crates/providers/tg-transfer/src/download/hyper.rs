//! HyperDL: downloads a file in parts over the helper clients at once, read from a copy in the dump chat.
//! `Hyper::new`: only when enabled with a dump chat and allowed helpers; `download`: `Ok(false)` if it couldn't start,
//! so one client downloads instead.

mod copy;
mod part;
pub(crate) mod plan;

use std::num::NonZero;
use std::path::Path;

use rmlx_telegram::lease::{Loads, Seat};
use rmlx_telegram::pool::Clients;
use rmlx_types::{DownloadJob, OptionValue, Settings, Transmission};
use tracing::warn;
use vaegram::Client;
use vaegram::types::Message;

use crate::download::fetch::{self, Meter};

#[derive(Debug)]
pub(super) struct Hyper<'a> {
    clients: &'a Clients,
    loads: &'a Loads,
    mode: Transmission,
    dump: i64,
    threads: usize,
    mem: i64,
}

impl<'a> Hyper<'a> {
    pub(super) fn new(
        job: &DownloadJob,
        settings: &dyn Settings,
        clients: &'a Clients,
        loads: &'a Loads,
        mode: Transmission,
    ) -> Option<Self> {
        let on = !matches!(settings.get("USE_HYPER"), Some(OptionValue::Bool(false)));
        let bots = mode != Transmission::User && !clients.helper_bots.is_empty();
        let users = mode != Transmission::Bot && (!clients.helper_users.is_empty() || clients.user.is_some());
        let threads = match settings.get("HYPER_THREADS") {
            Some(OptionValue::Int(n)) => usize::try_from(n).unwrap_or(0),
            _ => 0,
        };
        let mem = match settings.get("MEM_BUDGET") {
            Some(OptionValue::Int(n)) => n,
            _ => 0,
        };
        let dump = job.upload_chat.filter(|_| on && (bots || users))?.chat;
        Some(Self { clients, loads, mode, dump, threads, mem })
    }

    pub(super) async fn download(
        &self,
        message: &Message,
        size: u64,
        path: &Path,
        meter: &Meter,
    ) -> Result<bool, vaegram::Error> {
        let Self { clients, loads, mode, dump, threads, mem } = *self;
        let id = match copy::into_dump(&clients.bot, message, dump).await {
            Ok(id) => id,
            Err(error) => {
                warn!(%error, dump, "HyperDL can't copy the message into the dump chat; using one client");
                return Ok(false);
            }
        };
        let seats: Vec<Seat> = clients.seats().collect();
        let cpus = std::thread::available_parallelism().map_or(1, NonZero::get);
        let picked = plan::pick(loads, &seats, mode, plan::threads(threads, seats.len(), cpus));
        let chosen: Vec<Client> = picked.iter().filter_map(|lease| clients.seat(lease.seat()).cloned()).collect();
        let copies: Vec<Message> = copy::as_seen_by(&chosen, dump, id).await.into_iter().flatten().collect();
        if copies.is_empty() {
            warn!(dump, "no HyperDL helper can read the dump chat; using one client");
            return Ok(false);
        }
        let file = tokio::fs::File::create(path).await?;
        file.set_len(size).await?;
        drop(file);
        let parts = plan::ranges(size, copies.len()).into_iter().zip((0..copies.len()).cycle()).collect();
        let budget = crate::budget(mem);
        part::run(parts, copies.len(), |helper, range| {
            fetch::range(&copies[helper], path, range, meter, Some(budget.as_ref()))
        })
        .await?;
        Ok(true)
    }
}
