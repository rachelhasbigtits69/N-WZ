//! Tool versions read once in the background at start. `read`: runs each tool; `get`, `all`: versions, `N/A` when not
//! installed, and in `all` nothing for an installed one not read; `note`: records one learnt at run time; `stamped`:
//! reads it from the program file, for qBittorrent's window client, which would answer in a message box; `parse`:
//! extracts it from a banner.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use tokio::task::JoinSet;

use crate::process::{self, Run};
use crate::registry::Registry;

pub const TOOLS: [(&str, &str, &str, &str); 8] = [
    ("aria2", "aria2c", "--version", "aria2 version"),
    ("qBittorrent", "qbittorrent-nox", "--version", "qBittorrent"),
    ("SABnzbd+", "sabnzbd", "--version", "-"),
    ("rclone", "rclone", "--version", "rclone"),
    ("yt-dlp", "yt-dlp", "--version", ""),
    ("ffmpeg", "ffmpeg", "-version", "ffmpeg version"),
    ("7z", "7z", "i", "7-Zip"),
    ("HatchZip", "hatchzip", "--version", "hatchzip"),
];

const STAMP: u64 = 4 << 20;
const LIMIT: Duration = Duration::from_secs(5);

static READ: OnceLock<BTreeMap<&'static str, String>> = OnceLock::new();
static FOUND: OnceLock<BTreeSet<&str>> = OnceLock::new();
static NOTED: Mutex<BTreeMap<&'static str, String>> = Mutex::new(BTreeMap::new());

pub const MEGA: &str = "MegaSDK";

pub async fn read(tools: &Registry, dir: &Path) {
    _ = FOUND.set(TOOLS.iter().filter(|(_, tool, ..)| tools.find(tool).is_some()).map(|(name, ..)| *name).collect());
    let mut runs = JoinSet::new();
    for (name, tool, arg, marker) in TOOLS {
        let Some(program) = tools.find(tool) else { continue };
        if windowed(&program) {
            runs.spawn_blocking(move || (name, stamped(&program).ok().flatten().unwrap_or_else(|| "-".into())));
            continue;
        }
        let run = Run { args: vec![arg.into()], timeout: Some(LIMIT), ..Run::new(program, dir) };
        runs.spawn(async move {
            let mut found = None;
            let ran = process::run(run, |line| {
                if found.is_none() {
                    found = parse(line, marker, name == "ffmpeg");
                }
            })
            .await;
            let version = match ran {
                Ok(_) => found.unwrap_or_else(|| "-".into()),
                Err(process::Error::Timeout(_)) => "Timeout".into(),
                Err(_) => "-".into(),
            };
            (name, version)
        });
    }
    let read = runs.join_all().await.into_iter().collect();
    _ = READ.set(read);
}

fn windowed(program: &Path) -> bool {
    program.file_stem().is_some_and(|name| name.eq_ignore_ascii_case("qbittorrent"))
}

fn stamped(program: &Path) -> io::Result<Option<String>> {
    let mut file = File::open(program)?;
    let start = file.metadata()?.len().saturating_sub(STAMP);
    file.seek(SeekFrom::Start(start))?;
    let mut end = Vec::new();
    file.take(STAMP).read_to_end(&mut end)?;
    let key: Vec<u8> = "ProductVersion\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
    let Some(at) = end.windows(key.len()).position(|bytes| bytes == key) else { return Ok(None) };
    let text = end[at + key.len()..].as_chunks::<2>().0.iter().map(|pair| char::from(pair[0]));
    let text: String = text.skip_while(|c| *c == '\0').take_while(|c| *c != '\0').take(32).collect();
    Ok(parse(&text, "", false))
}

#[must_use]
pub fn get(name: &str) -> &'static str {
    READ.get().and_then(|read| read.get(name)).map_or("N/A", String::as_str)
}

pub fn note(name: &'static str, version: &str) {
    if let Ok(mut noted) = NOTED.lock() {
        noted.insert(name, version.trim_start_matches('v').to_owned());
    }
}

#[must_use]
pub fn all() -> Vec<(&'static str, String)> {
    let noted = NOTED.lock().map(|noted| noted.clone()).unwrap_or_default();
    let found = |name| FOUND.get().is_some_and(|found| found.contains(name));
    let version = |name| {
        let version = noted.get(name).map_or_else(|| get(name), String::as_str);
        let unread = matches!(version, "-" | "Timeout") || (version == "N/A" && found(name));
        (name, if unread { String::new() } else { version.to_owned() })
    };
    TOOLS.iter().map(|(name, ..)| *name).chain([MEGA]).map(version).collect()
}

fn parse(line: &str, marker: &str, suffix: bool) -> Option<String> {
    let rest = &line[line.find(marker)? + marker.len()..];
    let word = rest
        .split_whitespace()
        .map(|w| w.strip_prefix('v').unwrap_or(w))
        .find(|w| w.starts_with(|c: char| c.is_ascii_digit()))?;
    let end = word.find(|c: char| !(c.is_ascii_digit() || c == '.')).unwrap_or(word.len());
    let (number, rest) = word.split_at(end);
    let tail = rest.strip_prefix('-').filter(|_| suffix).map_or("", |r| {
        let end = r.find(|c: char| !(c.is_alphanumeric() || c == '_')).unwrap_or(r.len());
        &rest[..=end]
    });
    Some(format!("{number}{tail}"))
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{parse, stamped, windowed};

    #[test]
    fn only_the_window_client_is_never_asked() {
        assert!(windowed(Path::new("tools/qbittorrent/qBittorrent.exe")) && windowed(Path::new("qbittorrent")));
        assert!(!windowed(Path::new("/usr/bin/qbittorrent-nox")) && !windowed(Path::new("sabnzbd")));
    }

    #[test]
    fn a_window_clients_version_is_read_from_its_file() {
        let dir = tempfile::tempdir().unwrap();
        let program = dir.path().join("qbittorrent.exe");
        let field = "ProductVersion\0\0v5.3.2\0\0D".encode_utf16().flat_map(u16::to_le_bytes);
        std::fs::write(&program, b"MZ\x90".iter().copied().chain(field).collect::<Vec<u8>>()).unwrap();
        assert_eq!(stamped(&program).unwrap().as_deref(), Some("5.3.2"));
        std::fs::write(&program, b"MZ").unwrap();
        assert_eq!(stamped(&program).unwrap(), None);
    }

    #[test]
    fn each_banner_gives_what_wzml_x_reads() {
        let rows = [
            ("aria2 version 1.37.0", "aria2 version", "1.37.0"),
            ("qBittorrent v4.6.7", "qBittorrent", "4.6.7"),
            ("rclone v1.68.2", "rclone", "1.68.2"),
            ("2024.12.06", "", "2024.12.06"),
            ("ffmpeg version 7.1-full_build-www.gyan.dev Copyright", "ffmpeg version", "7.1-full_build"),
            ("7-Zip (z) 24.09 (x64) : Copyright (c) 1999-2024 Igor Pavlov", "7-Zip", "24.09"),
            ("7-Zip [64] 16.02 : Copyright", "7-Zip", "16.02"),
            ("hatchzip 0.2.1", "hatchzip", "0.2.1"),
            ("sabnzbd-4.5.1", "-", "4.5.1"),
        ];
        for (line, marker, version) in rows {
            assert_eq!(parse(line, marker, marker == "ffmpeg version").as_deref(), Some(version), "{line}");
        }
        assert_eq!(parse("Usage: aria2c", "aria2 version", false), None);
    }
}
