//! Test fixture downloader that takes magnets and writes 64 KiB into `download.bin` after a short wait; for
//! `magnet:empty` it makes no file.

use std::time::Duration;

use rmlx_plugin_api::downloader::{Guest, export_downloader};
use rmlx_plugin_api::fs::{self, Folder, Mode};
use rmlx_plugin_api::task;
use rmlx_plugin_api::types::{Error, Source, TaskFile};

const SIZE: u64 = 64 << 10;
const CHUNK: usize = 16 << 10;

struct Downloader;

impl Guest for Downloader {
    fn accepts(source: Source) -> Option<u8> {
        matches!(source, Source::Magnet(_)).then_some(1)
    }

    fn download(source: Source) -> Result<Vec<TaskFile>, Error> {
        if matches!(source, Source::Magnet(magnet) if magnet == "magnet:empty") {
            return Ok(Vec::new());
        }
        task::progress(0, Some(SIZE));
        std::thread::sleep(Duration::from_millis(50));
        let file = fs::open(Folder::Task, "download.bin", Mode::Write)?;
        let mut done = 0;
        while done < SIZE {
            fs::write(file, &[7; CHUNK])?;
            done += CHUNK as u64;
            task::progress(done, Some(SIZE));
        }
        fs::close(file);
        Ok(vec![TaskFile { file, path: "download.bin".into(), size: SIZE }])
    }
}

export_downloader!(Downloader);
