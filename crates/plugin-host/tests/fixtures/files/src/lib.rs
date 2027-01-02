//! Test fixture uploader whose destination text scripts `fs` and `task` calls: read, write, list, remove, upload and
//! ask.

use rmlx_plugin_api::fs::{self, Folder, Mode};
use rmlx_plugin_api::task;
use rmlx_plugin_api::types::{Error, UploadJob, Uploaded};
use rmlx_plugin_api::uploader::{Guest, export_uploader};

struct Files;

fn folder(name: &str) -> Folder {
    if name == "data" { Folder::PluginData } else { Folder::Task }
}

fn read_all(folder: Folder, path: &str) -> Result<Vec<u8>, Error> {
    let file = fs::open(folder, path, Mode::Read)?;
    let mut out = Vec::new();
    loop {
        let chunk = fs::read(file, 4096)?;
        if chunk.is_empty() {
            break;
        }
        out.extend(chunk);
    }
    fs::close(file);
    Ok(out)
}

fn unknown(script: &str) -> Error {
    Error::failed("plugin_failed", format!("unknown {script:?}"))
}

impl Guest for Files {
    fn upload(job: UploadJob) -> Result<Uploaded, Error> {
        let script = job.destination.clone().unwrap_or_default();
        let (verb, rest) = script.split_once(' ').unwrap_or((&script, ""));
        let said = match verb {
            "read" => {
                let (place, path) = rest.split_once(' ').ok_or_else(|| unknown(&script))?;
                String::from_utf8_lossy(&read_all(folder(place), path)?).into_owned()
            }
            "write" => {
                let (place, rest) = rest.split_once(' ').ok_or_else(|| unknown(&script))?;
                let (path, text) = rest.split_once(' ').ok_or_else(|| unknown(&script))?;
                let file = fs::open(folder(place), path, Mode::Write)?;
                fs::write(file, text.as_bytes())?;
                fs::close(file);
                "ok".to_owned()
            }
            "list" => {
                let (place, path) = match rest.split_once(' ') {
                    Some((place, path)) => (place, path),
                    None => (rest, ""),
                };
                fs::list(folder(place), path)?.iter().map(|entry| entry.name.clone()).collect::<Vec<_>>().join(",")
            }
            "remove" => {
                let (place, path) = rest.split_once(' ').ok_or_else(|| unknown(&script))?;
                fs::remove(folder(place), path)?;
                "ok".to_owned()
            }
            "upload" => {
                let total = job.files.iter().map(|file| file.size).sum();
                let mut done = 0;
                for file in &job.files {
                    done += read_all(Folder::Task, &file.path)?.len() as u64;
                    task::progress(done, Some(total));
                }
                done.to_string()
            }
            "ask" => task::ask("pick", &["a".to_owned(), "b".to_owned()])?.to_string(),
            _ => return Err(unknown(&script)),
        };
        Ok(Uploaded { links: Vec::new(), path: Some(said) })
    }
}

export_uploader!(Files);
