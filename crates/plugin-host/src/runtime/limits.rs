//! Per-plugin limits on CPU, memory, time, concurrency, sizes and log rate. `Limits`: the defaults; `MemoryCap`: traps
//! growth past the cap with `OverMemory`; `Log`: rate-limited plugin log. CPU time excludes host calls.

use std::fmt;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use rmlx_plugin_api::host::log::Level;
use wasmtime::ResourceLimiter;

const LOG_LINES: u32 = 20;
const LOG_WINDOW: Duration = Duration::from_secs(10);
const TABLE_ELEMENTS: usize = 100_000;

#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub cpu: Duration,
    pub wall: Duration,
    pub memory: usize,
    pub calls: usize,
    pub response: usize,
    pub kv: usize,
    pub ai: Duration,
    pub cleanup: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            cpu: Duration::from_secs(10),
            wall: Duration::from_secs(120),
            memory: 256 << 20,
            calls: 4,
            response: 16 << 20,
            kv: 1 << 20,
            ai: Duration::from_secs(60),
            cleanup: Duration::from_secs(15),
        }
    }
}

#[derive(Debug)]
pub(crate) struct MemoryCap(pub(crate) usize);

#[derive(Debug)]
pub(crate) struct OverMemory;

impl fmt::Display for OverMemory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the plugin went over its memory limit")
    }
}

impl std::error::Error for OverMemory {}

impl ResourceLimiter for MemoryCap {
    fn memory_growing(&mut self, _: usize, desired: usize, maximum: Option<usize>) -> wasmtime::Result<bool> {
        if desired > self.0 {
            return Err(wasmtime::Error::new(OverMemory));
        }
        Ok(maximum.is_none_or(|max| desired <= max))
    }

    fn table_growing(&mut self, _: usize, desired: usize, maximum: Option<usize>) -> wasmtime::Result<bool> {
        Ok(desired <= TABLE_ELEMENTS && maximum.is_none_or(|max| desired <= max))
    }
}

#[derive(Debug)]
pub(crate) struct Log {
    plugin: String,
    window: Mutex<(Instant, u32)>,
}

impl Log {
    pub(crate) fn new(plugin: &str) -> Self {
        Self { plugin: plugin.into(), window: Mutex::new((Instant::now(), 0)) }
    }

    pub(crate) fn write(&self, level: Level, message: &str) {
        let lines = {
            let mut window = self.window.lock().unwrap_or_else(PoisonError::into_inner);
            if window.0.elapsed() >= LOG_WINDOW {
                *window = (Instant::now(), 0);
            }
            window.1 += 1;
            window.1
        };
        let plugin = &self.plugin;
        if lines > LOG_LINES {
            if lines == LOG_LINES + 1 {
                tracing::warn!(plugin, "log lines dropped: over {LOG_LINES} per 10 s");
            }
            return;
        }
        match level {
            Level::Debug => tracing::debug!(plugin, "{message}"),
            Level::Info => tracing::info!(plugin, "{message}"),
            Level::Warn => tracing::warn!(plugin, "{message}"),
            Level::Error => tracing::error!(plugin, "{message}"),
        }
    }
}
