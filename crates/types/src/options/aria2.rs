//! `check`: refuses aria2 options that run programs, touch files outside the task or reach the RPC.

const REFUSED: &[&str] = &[
    "conf-path",
    "daemon",
    "dir",
    "dht-file-path",
    "dht-file-path6",
    "enable-rpc",
    "index-out",
    "input-file",
    "load-cookies",
    "log",
    "netrc-path",
    "out",
    "save-cookies",
    "save-session",
    "server-stat-if",
    "server-stat-of",
    "stop-with-process",
    "torrent-file",
    "metalink-file",
    "ca-certificate",
    "certificate",
    "private-key",
];

pub fn check(name: &str) -> Result<(), String> {
    let name = name.trim().trim_start_matches("--");
    let refused = name.starts_with("on-") || name.starts_with("rpc-") || REFUSED.contains(&name);
    if refused { Err(name.to_owned()) } else { Ok(()) }
}
