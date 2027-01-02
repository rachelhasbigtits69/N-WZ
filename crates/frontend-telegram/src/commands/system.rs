//! The bot's own commands: help, ping, log, stats, memory, shell, restarts and session export.

pub mod export;
pub mod help;
pub mod log;
pub mod memory;
pub mod migrated;
pub mod ping;
pub mod restart;
pub mod shell;
pub mod stats;

#[cfg(not(test))]
pub(super) const BUILD: [&str; 4] = [
    std::env::consts::OS,
    std::env::consts::ARCH,
    rmlx_engine::VERSION,
    match rmlx_engine::COMMIT {
        Some(commit) => commit,
        None => "",
    },
];
#[cfg(test)]
pub(super) const BUILD: [&str; 4] = ["linux", "x86_64", "1.2.3", ""];
