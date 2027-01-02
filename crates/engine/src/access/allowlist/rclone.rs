//! Allowlist of rclone flags a `User` may set. `check`: refuses any flag off the list, or a value that is itself a
//! flag; nothing naming a config, file, command or remote control passes.

const ALLOWED: &[&str] = &[
    "b2-chunk-size",
    "buffer-size",
    "bwlimit",
    "checkers",
    "checksum",
    "contimeout",
    "drive-acknowledge-abuse",
    "drive-chunk-size",
    "drive-keep-revision-forever",
    "drive-pacer-burst",
    "drive-pacer-min-sleep",
    "drive-server-side-across-configs",
    "drive-skip-gdocs",
    "drive-stop-on-upload-limit",
    "drive-upload-cutoff",
    "drive-use-trash",
    "dropbox-chunk-size",
    "exclude",
    "fast-list",
    "ignore-case",
    "ignore-checksum",
    "ignore-existing",
    "ignore-size",
    "include",
    "low-level-retries",
    "max-age",
    "max-backlog",
    "max-depth",
    "max-size",
    "max-transfer",
    "metadata",
    "min-age",
    "min-size",
    "multi-thread-cutoff",
    "multi-thread-streams",
    "no-traverse",
    "no-update-modtime",
    "onedrive-chunk-size",
    "order-by",
    "retries",
    "retries-sleep",
    "s3-chunk-size",
    "s3-upload-concurrency",
    "size-only",
    "timeout",
    "tpslimit",
    "tpslimit-burst",
    "transfers",
    "update",
    "use-mmap",
    "user-agent",
];

pub fn check(flags: &str) -> Result<(), String> {
    for flag in flags.split('|').map(str::trim).filter(|f| !f.is_empty()) {
        let (name, value) = flag.split_once(':').unwrap_or((flag, ""));
        let name = name.trim();
        let bare = name.trim_start_matches('-').to_lowercase().replace('_', "-");
        if !ALLOWED.contains(&bare.as_str()) || value.trim_start().starts_with('-') {
            return Err(name.to_owned());
        }
    }
    Ok(())
}
