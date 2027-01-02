//! Test fixture plugin that is both extractor and compressor, copying its input after a short wait so cancel can be
//! tested.

use std::time::Duration;

use rmlx_plugin_api::compressor::{self, export_compressor};
use rmlx_plugin_api::extractor::{self, export_extractor};
use rmlx_plugin_api::fs::{self, Folder, Mode};
use rmlx_plugin_api::task;
use rmlx_plugin_api::types::{ArchiveFormat, CompressJob, Error, ExtractJob, FileHandle, TaskFile};

struct Archive;

fn read_all(file: FileHandle) -> Result<Vec<u8>, Error> {
    let mut out = Vec::new();
    loop {
        let chunk = fs::read(file, 4096)?;
        if chunk.is_empty() {
            return Ok(out);
        }
        out.extend(chunk);
    }
}

fn copy(from: &[TaskFile], path: String) -> Result<Vec<TaskFile>, Error> {
    let total = from.iter().map(|file| file.size).sum();
    task::progress(0, Some(total));
    std::thread::sleep(Duration::from_millis(50));
    let out = fs::open(Folder::Task, &path, Mode::Write)?;
    let mut done = 0;
    for file in from {
        let bytes = read_all(file.file)?;
        fs::write(out, &bytes)?;
        done += bytes.len() as u64;
        task::progress(done, Some(total));
    }
    fs::close(out);
    Ok(vec![TaskFile { file: out, path, size: done }])
}

impl extractor::Guest for Archive {
    fn handles(file: TaskFile) -> Option<u8> {
        file.path.ends_with(".zip").then_some(1)
    }

    fn extract(job: ExtractJob) -> Result<Vec<TaskFile>, Error> {
        let name = job.archive.path.rsplit('/').next().unwrap_or_default().to_owned();
        copy(&[job.archive], format!("{}/{name}.out", job.into))
    }
}

impl compressor::Guest for Archive {
    fn formats() -> Vec<ArchiveFormat> {
        vec![ArchiveFormat::Zip]
    }

    fn compress(job: CompressJob) -> Result<Vec<TaskFile>, Error> {
        copy(&job.files, job.output)
    }
}

export_extractor!(Archive);
export_compressor!(Archive);
