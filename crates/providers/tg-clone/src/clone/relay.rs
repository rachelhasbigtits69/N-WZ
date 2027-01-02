//! Relays every unit to each destination, counting copied, restricted and failed messages. `run`: the whole relay;
//! `job`: one unit or forward batch; `fan_out`: to all destinations, dropping those that refuse posts; `send`: retries
//! flood waits up to a cap; `pace`: pause grows with floods, shrinks when clean; `Tally`: the outcome.

use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use rmlx_telegram::flood::{self, FloodError};
use rmlx_types::{ChatRef, TaskCtx};
use tracing::{info, warn};
use vaegram::Error;

use super::courier::{Courier, Sent};
use super::message::Msg;
use super::source::Units;

const FORWARD_BATCH: usize = 100;

const MAX_FLOOD_WAIT: Duration = Duration::from_secs(600);
const RESTRICTED_STREAK: u32 = 3;
const PACE_MAX: u64 = 4000;
const PACE_STEP: u64 = 250;
const PACE_COOL: u32 = 20;
const FAILED_KEEP: usize = 200;

const DEST_FATAL: [&str; 6] = [
    "CHAT_WRITE_FORBIDDEN",
    "CHAT_SEND_MEDIA_FORBIDDEN",
    "CHANNEL_PRIVATE",
    "PEER_ID_INVALID",
    "CHAT_ADMIN_REQUIRED",
    "USER_BANNED_IN_CHANNEL",
];

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Tally {
    pub copied: u32,
    pub seen: u32,
    pub processed_bytes: u64,
    pub restricted: Vec<i64>,
    pub failures: u32,
    pub failed: Vec<(i32, String)>,
    pub first_link: Option<String>,
    pub dropped: u32,
    pub fetched: u32,
    pub floods: u32,
    pub pace_ms: u64,
    pub dead_chats: u32,
}

struct Relay<'a> {
    courier: &'a dyn Courier,
    dests: Vec<ChatRef>,
    forward: bool,
    asked: u32,
    ctx: &'a TaskCtx,
    tally: Tally,
    planned: u64,
    floods: AtomicU32,
    flooded_at: u32,
    pace: u64,
    clean: u32,
    streak: u32,
}

struct Aborted;

pub(crate) async fn run(
    courier: &dyn Courier,
    units: &mut Units<'_>,
    dests: Vec<ChatRef>,
    forward: bool,
    asked: u32,
    ctx: &TaskCtx,
) -> Result<Tally, Error> {
    let mut relay = Relay {
        courier,
        dests,
        forward,
        asked,
        ctx,
        tally: Tally::default(),
        planned: 0,
        floods: AtomicU32::new(0),
        flooded_at: 0,
        pace: 0,
        clean: 0,
        streak: 0,
    };
    relay.relay(units).await?;
    relay.tally.dropped = units.dropped;
    relay.tally.fetched = units.fetched;
    relay.tally.floods = relay.floods.load(Ordering::Relaxed);
    relay.tally.pace_ms = relay.pace;
    Ok(relay.tally)
}

impl Relay<'_> {
    async fn relay(&mut self, units: &mut Units<'_>) -> Result<(), Error> {
        let mut held: Vec<Vec<Msg>> = Vec::new();
        let mut span = 0;
        while let Some(unit) = units.next().await? {
            if self.ctx.cancel.is_cancelled() || self.dests.is_empty() {
                return Ok(());
            }
            let mut batch = Vec::new();
            if self.forward && unit.iter().any(|m| m.protected) {
                batch.push(std::mem::take(&mut held));
                batch.push(vec![unit]);
                span = 0;
            } else if self.forward {
                if !held.is_empty() && span + unit.len() > FORWARD_BATCH {
                    span = 0;
                    batch.push(std::mem::take(&mut held));
                }
                span += unit.len();
                held.push(unit);
            } else {
                batch.push(vec![unit]);
            }
            for job in batch {
                if !self.job(job).await {
                    return Ok(());
                }
            }
        }
        self.job(held).await;
        Ok(())
    }

    async fn job(&mut self, job: Vec<Vec<Msg>>) -> bool {
        if job.is_empty() {
            return true;
        }
        let span: usize = job.iter().map(|unit| unit.len()).sum();
        let weight: u64 = job.iter().flat_map(|unit| unit.iter()).map(|m| m.size).sum();
        self.planned += weight;
        self.ctx.progress.set_total(self.planned);
        let label = label(&job);
        self.note(&label);
        let sent = if job.iter().any(|unit| unit.iter().any(|m| m.protected)) {
            self.restrict(&job);
            false
        } else {
            match self.fan_out(&job).await {
                Ok(sent) => sent,
                Err(Aborted) => return false,
            }
        };
        if sent {
            self.streak = 0;
            self.tally.copied += span as u32;
            self.tally.processed_bytes += weight;
            self.ctx.progress.set_done(self.tally.processed_bytes);
        } else {
            self.streak += 1;
            if self.streak >= RESTRICTED_STREAK && self.tally.copied == 0 {
                info!("clone stopped early, nothing is copyable");
                self.tally.seen += span as u32;
                return false;
            }
        }
        self.tally.seen += span as u32;
        self.counted();
        self.pace().await;
        true
    }

    async fn fan_out(&mut self, job: &[Vec<Msg>]) -> Result<bool, Aborted> {
        let ids: Vec<i32> = job.iter().flat_map(|unit| unit.iter().map(|m| m.id)).collect();
        let from = job[0][0].chat;
        let mut landed = false;
        for dest in self.dests.clone() {
            if self.ctx.cancel.is_cancelled() {
                return Err(Aborted);
            }
            let sent = match self.send(dest, job, from, &ids).await {
                Ok(sent) => sent,
                Err(FloodError::Cancelled) => return Err(Aborted),
                Err(FloodError::Telegram(e)) if e.is("CHAT_FORWARDS_RESTRICTED") => {
                    self.restrict(job);
                    return Ok(false);
                }
                Err(FloodError::Telegram(e)) if DEST_FATAL.iter().any(|name| e.is(name)) => {
                    warn!(chat = dest.chat, error = %e, "clone destination dropped");
                    self.dests.retain(|d| *d != dest);
                    self.tally.dead_chats += 1;
                    continue;
                }
                Err(FloodError::Telegram(e)) => {
                    self.tally.failures += 1;
                    if self.tally.failed.len() < FAILED_KEEP {
                        self.tally.failed.push((ids[0], e.to_string()));
                    }
                    return Ok(false);
                }
            };
            landed = true;
            if self.tally.first_link.is_none() {
                self.tally.first_link = sent.and_then(|s| s.link);
            }
        }
        Ok(landed)
    }

    async fn send(&self, dest: ChatRef, job: &[Vec<Msg>], from: i64, ids: &[i32]) -> Result<Option<Sent>, FloodError> {
        flood::retry(&self.ctx.cancel, Some(MAX_FLOOD_WAIT), || async {
            let sent = if self.forward || job.len() > 1 {
                self.courier.forward(dest, from, ids).await.map(|sent| sent.into_iter().next())
            } else if job[0].len() > 1 {
                self.courier.copy_group(dest, from, job[0][0].id).await.map(Some)
            } else {
                self.courier.copy(dest, from, job[0][0].id).await.map(Some)
            };
            if sent.as_ref().is_err_and(|e| e.flood_wait().is_some()) {
                self.floods.fetch_add(1, Ordering::Relaxed);
            }
            sent
        })
        .await
    }

    fn restrict(&mut self, job: &[Vec<Msg>]) {
        self.tally.restricted.extend(job.iter().flat_map(|unit| unit.iter()).map(|m| i64::from(m.id)));
    }

    fn note(&self, label: &str) {
        let (seen, asked) = (self.tally.seen, self.asked);
        self.ctx.progress.update_detail(|d| {
            d.stage = "Clone".into();
            d.sub_name = label.to_owned();
            d.count = (seen, asked);
        });
    }

    fn counted(&self) {
        let (seen, asked) = (self.tally.seen, self.asked);
        self.ctx.progress.update_detail(|d| d.count = (seen, asked));
    }

    async fn pace(&mut self) {
        let floods = self.floods.load(Ordering::Relaxed);
        if floods > self.flooded_at {
            self.flooded_at = floods;
            self.pace = (self.pace + PACE_STEP).min(PACE_MAX);
            self.clean = 0;
        } else if self.pace > 0 {
            self.clean += 1;
            if self.clean >= PACE_COOL {
                self.clean = 0;
                self.pace = self.pace.saturating_sub(PACE_STEP);
            }
        }
        if self.pace > 0 {
            tokio::time::sleep(Duration::from_millis(self.pace)).await;
        }
    }
}

fn label(job: &[Vec<Msg>]) -> String {
    if job.len() > 1 {
        let span: usize = job.iter().map(|unit| unit.len()).sum();
        return format!("batch of {span}");
    }
    let unit = &job[0];
    if unit.len() > 1 {
        return format!("album of {}", unit.len());
    }
    let m = &unit[0];
    if m.name.is_empty() { format!("message {}", m.id) } else { m.name.clone() }
}
