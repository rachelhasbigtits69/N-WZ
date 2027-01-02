//! Crash and error reports to the owner's PM with `ENABLE_TELEMETRY` on; nothing else leaves the bot. `install`,
//! `reports`: set up and hand out; `event`: turns `ERROR` logs into reports, never recursively; `tail`, `read_tail`:
//! recent log lines; `report`: debounces repeats of one kind and target.

use std::cell::Cell;
use std::collections::HashMap;
use std::fmt;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use rmlx_types::{OptionValue, Settings};
use tokio::sync::mpsc;
use tracing::field::{Field, Visit};

use crate::config::settings::Config;

const DEBOUNCE: Duration = Duration::from_secs(300);
const TAIL: usize = 20;
const TAIL_BYTES: u64 = 64 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub error: String,
    pub backtrace: String,
}

struct Reporter {
    settings: Arc<dyn Settings>,
    log: PathBuf,
    sent: Mutex<HashMap<(String, String), Instant>>,
    reports: mpsc::Sender<Report>,
    receiver: Mutex<Option<mpsc::Receiver<Report>>>,
}

static REPORTER: OnceLock<Reporter> = OnceLock::new();

thread_local! {
    static BUSY: Cell<bool> = const { Cell::new(false) };
}

pub fn install(config: &Arc<Config>, data: &Path) {
    let _ = REPORTER.set(Reporter::new(Arc::clone(config) as Arc<dyn Settings>, data.join("logs").join("rmlx.log")));
}

#[must_use]
pub fn reports() -> Option<mpsc::Receiver<Report>> {
    REPORTER.get()?.receiver.lock().unwrap_or_else(PoisonError::into_inner).take()
}

pub fn event(event: &tracing::Event<'_>) {
    let Some(reporter) = REPORTER.get().filter(|r| r.on()) else { return };
    if BUSY.replace(true) {
        return;
    }
    let mut fields = Fields::default();
    event.record(&mut fields);
    let meta = event.metadata();
    let at = format!("{}:{}", meta.file().unwrap_or_default(), meta.line().unwrap_or_default());
    let (kind, backtrace) = match fields.backtrace {
        Some(backtrace) => (fields.message.lines().next().unwrap_or_default().to_owned(), backtrace),
        None => (at.clone(), format!("Logged at {at} in {}", meta.target())),
    };
    reporter.report(kind, meta.target(), Report { error: fields.message, backtrace }, Instant::now());
    BUSY.set(false);
}

pub async fn tail() -> String {
    let Some(log) = REPORTER.get().map(|r| r.log.clone()) else { return String::new() };
    tokio::task::spawn_blocking(move || read_tail(&log)).await.unwrap_or_default()
}

fn read_tail(log: &Path) -> String {
    let mut bytes = Vec::new();
    if let Ok(mut file) = File::open(log) {
        let start = file.metadata().map_or(0, |m| m.len().saturating_sub(TAIL_BYTES));
        if file.seek(SeekFrom::Start(start)).and_then(|_| file.read_to_end(&mut bytes)).is_err() {
            return String::new();
        }
    }
    let text = String::from_utf8_lossy(&bytes);
    let lines: Vec<_> = text.lines().collect();
    lines[lines.len().saturating_sub(TAIL)..].join("\n")
}

impl Reporter {
    fn new(settings: Arc<dyn Settings>, log: PathBuf) -> Self {
        let (reports, receiver) = mpsc::channel(8);
        Self { settings, log, sent: Mutex::default(), reports, receiver: Mutex::new(Some(receiver)) }
    }

    fn on(&self) -> bool {
        self.settings.get("ENABLE_TELEMETRY") == Some(OptionValue::Bool(true))
    }

    fn report(&self, kind: String, target: &str, report: Report, now: Instant) {
        if !self.on() {
            return;
        }
        let mut sent = self.sent.lock().unwrap_or_else(PoisonError::into_inner);
        let key = (kind, target.to_owned());
        if sent.get(&key).is_some_and(|last| now.duration_since(*last) < DEBOUNCE) {
            return;
        }
        sent.insert(key, now);
        let _ = self.reports.try_send(report);
    }
}

#[derive(Default)]
struct Fields {
    message: String,
    backtrace: Option<String>,
}

impl Visit for Fields {
    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        match field.name() {
            "message" => self.message.insert_str(0, &format!("{value:?}")),
            "backtrace" => self.backtrace = Some(format!("{value:?}")),
            name => self.message.push_str(&format!(" {name}={value:?}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
    use std::time::{Duration, Instant};

    use rmlx_types::{OptionValue, Settings};

    use super::{Report, Reporter};

    struct Switch(AtomicBool);

    impl Settings for Switch {
        fn get(&self, key: &str) -> Option<OptionValue> {
            (key == "ENABLE_TELEMETRY").then(|| OptionValue::Bool(self.0.load(SeqCst)))
        }
    }

    #[test]
    fn the_same_error_twice_in_ten_seconds_sends_one_report_and_none_when_off() {
        let on = Arc::new(Switch(AtomicBool::new(true)));
        let reporter = Reporter::new(Arc::clone(&on) as Arc<dyn Settings>, PathBuf::new());
        let mut reports = reporter.receiver.lock().unwrap().take().unwrap();
        let report = || Report { error: "upload failed".into(), backtrace: String::new() };
        let now = Instant::now();
        reporter.report("ul.rs:10".into(), "rmlx_engine", report(), now);
        reporter.report("ul.rs:10".into(), "rmlx_engine", report(), now + Duration::from_secs(10));
        assert_eq!(reports.try_recv().unwrap(), report());
        assert!(reports.try_recv().is_err(), "the second one is debounced");
        reporter.report("ul.rs:10".into(), "rmlx_frontend_web", report(), now + Duration::from_secs(10));
        assert_eq!(reports.try_recv().unwrap(), report(), "another target reports at once");
        reporter.report("ul.rs:10".into(), "rmlx_engine", report(), now + Duration::from_secs(301));
        assert_eq!(reports.try_recv().unwrap(), report(), "300 s later it reports again");

        on.0.store(false, SeqCst);
        reporter.report("dl.rs:20".into(), "rmlx_engine", report(), now);
        assert!(reports.try_recv().is_err(), "telemetry off sends nothing");
    }
}
