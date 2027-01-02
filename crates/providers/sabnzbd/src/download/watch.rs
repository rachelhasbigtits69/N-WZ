//! Watches a job to its end through queue then history. `run`: polls until completed, failed, cancelled or left with no
//! usable server; `queue`, `history`: report progress and naming; `stage`, `percent`, `ratio`, `speed`, `seconds`,
//! `bytes`: parse SABnzbd's text values.

use std::time::Duration;

use rmlx_types::{TaskCtx, TaskError};

use crate::download::api::{Api, ApiError, Done, Slot};
use crate::download::daemon::failed;

#[cfg(test)]
mod tests;

const MISSES: u32 = 20;

#[derive(Default)]
struct Watch {
    errors: u32,
    missing: u32,
    blocked: u32,
    named: bool,
    last: String,
}

enum Found {
    Queue(Slot, Option<String>),
    History(Done),
    Neither,
}

pub(crate) async fn run(api: &Api, id: &str, ctx: &TaskCtx, poll: Duration) -> Result<Done, TaskError> {
    let mut watch = Watch::default();
    loop {
        let step: Option<Result<Found, ApiError>> = ctx
            .cancel
            .run_until_cancelled(async {
                if let Some(slot) = api.queue(Some(id)).await?.first() {
                    let blocked = if slot.mb == slot.mbleft { api.blocked().await.ok().flatten() } else { None };
                    return Ok(Found::Queue(slot.clone(), blocked));
                }
                Ok(match api.history(Some(id)).await?.first() {
                    Some(done) => Found::History(done.clone()),
                    None => Found::Neither,
                })
            })
            .await;
        match step {
            None => return Err(TaskError::Cancelled),
            Some(Err(error)) => {
                watch.errors += 1;
                if watch.errors >= MISSES {
                    return Err(failed(error));
                }
                tracing::warn!(%error, "SABnzbd unavailable");
            }
            Some(Ok(found)) => {
                watch.errors = 0;
                match found {
                    Found::Queue(slot, blocked) => {
                        watch.missing = 0;
                        watch.blocked = if blocked.is_some() { watch.blocked + 1 } else { 0 };
                        if let Some(error) = blocked.filter(|_| watch.blocked >= MISSES) {
                            return Err(failed(error));
                        }
                        if let Some(error) = queue(&slot, ctx, &mut watch) {
                            return Err(error);
                        }
                    }
                    Found::History(done) => {
                        watch.missing = 0;
                        match history(&done, ctx, &mut watch) {
                            Ok(true) => return Ok(done),
                            Ok(false) => {}
                            Err(error) => return Err(error),
                        }
                    }
                    Found::Neither => {
                        watch.missing += 1;
                        if watch.missing >= MISSES {
                            return Err(TaskError::failed("tg_nzb.gone", "in neither the queue nor the history"));
                        }
                    }
                }
            }
        }
        if ctx.cancel.run_until_cancelled(tokio::time::sleep(poll)).await.is_none() {
            return Err(TaskError::Cancelled);
        }
    }
}

fn queue(slot: &Slot, ctx: &TaskCtx, watch: &mut Watch) -> Option<TaskError> {
    if slot.labels.first().is_some_and(|label| label == "ALTERNATIVE") {
        return Some(TaskError::failed("tg_nzb.duplicate", "duplicated job"));
    }
    let key = if slot.mb == slot.mbleft { "tg_nzb.stage.queuedl" } else { stage(&slot.status).unwrap_or("") };
    ctx.progress.update_detail(|d| d.stage = key.to_owned());
    watch.last = key.to_owned();
    ctx.progress.set_total(bytes(slot.mb));
    ctx.progress.set_done(bytes(slot.mb - slot.mbleft));
    ctx.progress.set_speed(speed(slot));
    if !watch.named && slot.status == "Downloading" && !slot.name.starts_with("Trying") {
        if slot.name.contains("apikey=") {
            tracing::warn!("SABnzbd's filename holds an apikey; it stays out of the task's name");
        } else {
            watch.named = true;
            ctx.progress.update_detail(|d| d.name = slot.name.clone());
        }
    }
    None
}

fn history(done: &Done, ctx: &TaskCtx, watch: &mut Watch) -> Result<bool, TaskError> {
    if done.status == "Completed" {
        return Ok(true);
    }
    if done.status == "Failed" {
        let message =
            if done.fail_message.is_empty() { "Download failed".to_owned() } else { done.fail_message.clone() };
        return Err(TaskError::with_args("tg_nzb.failed", &[("error", &message)], message.clone()));
    }
    if let Some(key) = stage(&done.status) {
        if watch.last != key {
            ctx.progress.restart(key);
            watch.last = key.to_owned();
        }
        ctx.progress.set_total(done.bytes);
        if let Some(pct) = percent(&done.status, &done.action_line) {
            ctx.progress.set_done((pct / 100.0 * done.bytes as f64) as u64);
        }
    }
    Ok(false)
}

fn stage(status: &str) -> Option<&'static str> {
    match status {
        "QuickCheck" => Some("tg_nzb.stage.quickcheck"),
        "Verifying" => Some("tg_nzb.stage.verifying"),
        "Repairing" => Some("tg_nzb.stage.repairing"),
        "Fetching" => Some("tg_nzb.stage.fetching"),
        "Moving" => Some("tg_nzb.stage.moving"),
        "Extracting" => Some("tg_nzb.stage.extracting"),
        _ => None,
    }
}

fn percent(status: &str, action_line: &str) -> Option<f64> {
    match status {
        "Verifying" => tail(action_line, "Verifying: ").split_once('/').and_then(|(done, total)| ratio(done, total)),
        "Repairing" => {
            let first = tail(action_line, "Repairing: ").split_whitespace().next()?;
            first.strip_suffix('%').unwrap_or(first).parse::<f64>().ok()
        }
        "Extracting" => {
            let marker = if action_line.contains("Unpacking") { "Unpacking: " } else { "Direct Unpack: " };
            tail(action_line, marker)
                .split_whitespace()
                .next()?
                .split_once('/')
                .and_then(|(done, total)| ratio(done, total))
        }
        _ => None,
    }
}

fn tail<'a>(text: &'a str, marker: &str) -> &'a str {
    text.rsplit(marker).next().unwrap_or("")
}

fn ratio(done: &str, total: &str) -> Option<f64> {
    let (done, total) = (done.parse::<f64>().ok()?, total.parse::<f64>().ok()?);
    Some((done.trunc() / total.trunc() * 10_000.0).round() / 100.0)
}

fn speed(slot: &Slot) -> u64 {
    if slot.mb == slot.mbleft {
        return 0;
    }
    let eta = seconds(&slot.timeleft);
    bytes(slot.mbleft).checked_div(eta).unwrap_or(0)
}

fn seconds(timeleft: &str) -> u64 {
    const WEIGHTS: [f64; 4] = [1.0, 60.0, 3600.0, 86400.0];
    let parts: Vec<Result<f64, _>> = timeleft.split(':').map(str::parse).collect();
    if parts.len() > WEIGHTS.len() {
        return 0;
    }
    let mut total = 0.0;
    for (part, weight) in parts.into_iter().rev().zip(WEIGHTS) {
        match part {
            Ok(n) => total += n * weight,
            Err(_) => return 0,
        }
    }
    total.max(0.0) as u64
}

fn bytes(mb: f64) -> u64 {
    (mb * 1048576.0) as u64
}
