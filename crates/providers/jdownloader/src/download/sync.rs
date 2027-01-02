//! "JDownloader Sync": keeps JDownloader's settings in `data/jdownloader/cfg.zip`. `pack`: zips `cfg/` atomically;
//! `unpack`: bounded unzip that skips entries escaping `cfg/`; `run`: asks JDownloader to exit, then packs;
//! `wait_for_exit`: waits up to 10 s for the port to close.

use std::fs::{self, File};
use std::io::{self, Read};
use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Component, Path};
use std::time::Duration;

use rmlx_tools::files;
use rmlx_types::TaskError;
use tokio::net::TcpStream;
use tokio::task::spawn_blocking;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use super::api::Api;
use super::{Jd, failed};

const MAX_ENTRIES: usize = 5000;
const MAX_TOTAL: u64 = 256 * 1024 * 1024;

pub(super) fn pack(cfg: &Path, zip: &Path) -> io::Result<()> {
    if let Some(parent) = zip.parent() {
        fs::create_dir_all(parent)?;
    }
    let temp = zip.with_extension("tmp");
    let packed = write(cfg, &temp);
    match packed {
        Ok(()) => fs::rename(&temp, zip),
        Err(error) => {
            _ = fs::remove_file(&temp);
            Err(error)
        }
    }
}

fn write(cfg: &Path, temp: &Path) -> io::Result<()> {
    let mut writer = ZipWriter::new(File::create(temp)?);
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    for path in files::walk(cfg)? {
        writer.start_file(entry_name(path.strip_prefix(cfg).unwrap_or(&path)), options)?;
        io::copy(&mut File::open(&path)?, &mut writer)?;
    }
    writer.finish()?;
    Ok(())
}

fn entry_name(path: &Path) -> String {
    path.components()
        .filter_map(|part| match part {
            Component::Normal(part) => Some(part.to_string_lossy()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("/")
}

pub(super) fn unpack(zip: &Path, cfg: &Path) -> io::Result<()> {
    let mut archive = ZipArchive::new(File::open(zip)?)?;
    fs::create_dir_all(cfg)?;
    let mut total = 0;
    for index in 0..archive.len() {
        if index >= MAX_ENTRIES {
            return Err(io::Error::other("the settings zip holds too many entries"));
        }
        let mut entry = archive.by_index(index)?;
        if !entry.is_file() {
            continue;
        }
        let raw = String::from_utf8_lossy(entry.name_raw());
        if !Path::new(raw.as_ref()).components().all(|part| matches!(part, Component::Normal(_))) {
            continue;
        }
        let Some(name) = entry.enclosed_name() else { continue };
        let out = cfg.join(&name);
        if let Some(parent) = out.parent() {
            fs::create_dir_all(parent)?;
        }
        let limit = MAX_TOTAL - total;
        let mut bounded = (&mut entry).take(limit + 1);
        let copied = io::copy(&mut bounded, &mut File::create(&out)?)?;
        if copied > limit {
            return Err(io::Error::other("the settings zip holds too much data"));
        }
        total += copied;
    }
    Ok(())
}

pub(super) async fn run(jd: &Jd) -> Result<(), TaskError> {
    let cfg = jd.daemon.state().join("cfg");
    if !cfg.is_dir() {
        return Err(failed("nothing to sync yet: JDownloader hasn't run"));
    }
    let zip = jd.data.join("jdownloader").join("cfg.zip");
    let session = jd.daemon.acquire().await?;
    let api = Api::connect(session.port).map_err(failed)?;
    api.exit_jd().await.map_err(failed)?;
    wait_for_exit(session.port).await;
    spawn_blocking(move || pack(&cfg, &zip)).await.map_err(failed)?.map_err(failed)?;
    drop(session);
    tokio::time::sleep(Duration::from_secs(2)).await;
    if let Err(error) = jd.daemon.acquire().await {
        tracing::warn!(%error, "couldn't restart JDownloader after the sync; the next task starts it");
    }
    Ok(())
}

async fn wait_for_exit(port: u16) {
    let stopped = async {
        loop {
            if TcpStream::connect(SocketAddr::from((Ipv4Addr::LOCALHOST, port))).await.is_err() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    };
    if tokio::time::timeout(Duration::from_secs(10), stopped).await.is_err() {
        tracing::warn!("JDownloader is still answering 10 s after its exit was asked");
    }
}

#[cfg(test)]
mod tests {
    use std::fs::{self, File};
    use std::io::Write;
    use std::path::PathBuf;

    use rmlx_tools::files;
    use zip::write::SimpleFileOptions;
    use zip::{CompressionMethod, ZipWriter};

    use super::{MAX_ENTRIES, pack, unpack};

    fn folder(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(name);
        _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn a_cfg_folder_round_trips_through_the_stored_zip() {
        let root = folder("rmlx-jd-sync-roundtrip");
        let cfg = root.join("cfg");
        fs::create_dir_all(cfg.join("sub")).unwrap();
        fs::write(cfg.join("a.json"), r#"{"a":1}"#).unwrap();
        fs::write(cfg.join("sub").join("b.json"), "b").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink("a.json", cfg.join("link.json")).unwrap();

        let zip = root.join("cfg.zip");
        pack(&cfg, &zip).unwrap();

        let out = root.join("out");
        unpack(&zip, &out).unwrap();
        assert_eq!(fs::read_to_string(out.join("a.json")).unwrap(), r#"{"a":1}"#);
        assert_eq!(fs::read_to_string(out.join("sub").join("b.json")).unwrap(), "b");
        assert_eq!(files::walk(&out).unwrap().len(), 2);
    }

    #[test]
    fn b_entries_escaping_cfg_are_skipped() {
        let root = folder("rmlx-jd-sync-escape");
        let zip = root.join("cfg.zip");
        let mut writer = ZipWriter::new(File::create(&zip).unwrap());
        let options = SimpleFileOptions::default();
        for name in ["../evil.txt", "/abs.txt", "foo/../bar.txt", "good.txt"] {
            writer.start_file(name, options).unwrap();
            writer.write_all(b"data").unwrap();
        }
        writer.finish().unwrap();

        let cfg = root.join("cfg");
        unpack(&zip, &cfg).unwrap();

        assert_eq!(fs::read_to_string(cfg.join("good.txt")).unwrap(), "data");
        assert_eq!(files::walk(&cfg).unwrap().len(), 1);
        assert!(!root.join("evil.txt").exists());
        assert!(!root.join("abs.txt").exists());
        assert!(!cfg.join("foo").exists());
    }

    #[test]
    fn c_more_than_5000_entries_is_refused() {
        let root = folder("rmlx-jd-sync-bound");
        let zip = root.join("cfg.zip");
        let mut writer = ZipWriter::new(File::create(&zip).unwrap());
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        for index in 0..=MAX_ENTRIES {
            writer.start_file(format!("f{index}"), options).unwrap();
            writer.write_all(b"x").unwrap();
        }
        writer.finish().unwrap();

        let cfg = root.join("cfg");
        let error = unpack(&zip, &cfg).unwrap_err();
        assert!(error.to_string().contains("too many entries"));
        assert!(cfg.join(format!("f{}", MAX_ENTRIES - 1)).is_file());
        assert!(!cfg.join(format!("f{MAX_ENTRIES}")).exists());
    }
}
