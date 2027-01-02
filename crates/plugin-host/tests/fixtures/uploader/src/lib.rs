//! Test fixture uploader that reads every file, reports progress and returns one link per file.

use std::time::Duration;

use rmlx_plugin_api::fs;
use rmlx_plugin_api::task;
use rmlx_plugin_api::types::{Error, Link, LinkKind, UploadJob, Uploaded};
use rmlx_plugin_api::uploader::{Guest, export_uploader};

struct Uploader;

impl Guest for Uploader {
    fn upload(job: UploadJob) -> Result<Uploaded, Error> {
        let total = job.files.iter().map(|file| file.size).sum();
        task::progress(0, Some(total));
        std::thread::sleep(Duration::from_millis(50));
        let (mut done, mut links) = (0, Vec::new());
        for file in job.files {
            let mut size = 0;
            loop {
                let chunk = fs::read(file.file, 4096)?;
                if chunk.is_empty() {
                    break;
                }
                size += chunk.len() as u64;
            }
            done += size;
            task::progress(done, Some(total));
            let url = format!("https://uploads.example.com/{}", file.path);
            links.push(Link { name: file.path, url, kind: LinkKind::Cloud, size: Some(size) });
        }
        Ok(Uploaded { links, path: job.destination })
    }
}

export_uploader!(Uploader);
