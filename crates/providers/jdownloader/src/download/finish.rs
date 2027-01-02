//! Finishes a JDownloader task once every package is done. `complete`: runs the `jd` heavy step under the throttle,
//! removes our packages from the download list without deleting files, and returns the task folder's files.

use std::io;
use std::path::Component;

use rmlx_tools::{files, throttle};
use rmlx_types::{Downloaded, FileEntry, FileKind, FileSet, OptionValue, TaskCtx, TaskError};

use super::api::Api;
use super::failed;

pub(super) async fn complete(api: &Api, ctx: &TaskCtx, ids: &[i64]) -> Result<Downloaded, TaskError> {
    let setting = match ctx.settings.get("THROTTLE_SERVICES") {
        Some(OptionValue::Str(text)) => Some(text),
        _ => None,
    };
    let _guard = throttle::hold(&["nzb"], throttle::throttled(setting.as_deref())).await;
    api.downloads().remove_links(&[], ids).await.map_err(failed)?;
    let folder = ctx.folder.clone();
    let entries =
        tokio::task::spawn_blocking(move || -> io::Result<Vec<FileEntry>> {
            let mut entries = Vec::new();
            for path in files::walk(&folder)? {
                let Some(relative) = path.strip_prefix(&folder).ok().filter(|relative| {
                    relative.components().all(|component| matches!(component, Component::Normal(_)))
                }) else {
                    continue;
                };
                let Some(size) = std::fs::metadata(&path).ok().map(|meta| meta.len()) else {
                    continue;
                };
                entries.push(FileEntry::new(relative, size, FileKind::Other));
            }
            Ok(entries)
        })
        .await
        .map_err(failed)?
        .map_err(failed)?;
    let total: u64 = entries.iter().map(|entry| entry.size).sum();
    ctx.progress.set_total(total);
    ctx.progress.set_done(total);
    ctx.progress.set_speed(0);
    Ok(Downloaded::from(FileSet::from(entries)))
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use async_trait::async_trait;
    use rmlx_testkit::Env;
    use rmlx_types::{OptionValue, Settings};

    use super::complete;
    use crate::download::api::Api;
    use crate::download::testing::Fake;

    struct Always;
    impl Settings for Always {
        fn get(&self, key: &str) -> Option<OptionValue> {
            (key == "THROTTLE_SERVICES").then(|| OptionValue::Str("always".to_owned()))
        }
    }

    struct Nzb(Arc<Mutex<Vec<String>>>);
    #[async_trait]
    impl rmlx_tools::throttle::Pause for Nzb {
        async fn pause(&self) {
            self.0.lock().unwrap().push("pause".to_owned());
        }
        async fn resume(&self) {
            self.0.lock().unwrap().push("resume".to_owned());
        }
    }

    #[tokio::test]
    async fn a_the_heavy_step_holds_nzb_paused_around_the_removal() {
        let fake = Fake::start();
        let log: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        fake.log_calls_into(Arc::clone(&log));
        rmlx_tools::throttle::register("nzb", Arc::new(Nzb(Arc::clone(&log))));
        let env = Env::start().await.unwrap();
        env.file("a.mkv", 100).unwrap();
        let mut ctx = env.ctx();
        ctx.settings = Arc::new(Always);
        let api = Api::connect(fake.port).unwrap();

        let out = complete(&api, &ctx, &[1]).await.unwrap();
        for _ in 0..1000 {
            if log.lock().unwrap().last().is_some_and(|event| event == "resume") {
                break;
            }
            tokio::task::yield_now().await;
        }

        assert_eq!(out.files.files.len(), 1);
        assert_eq!(out.files.files[0].size, 100);
        let events = log.lock().unwrap().clone();
        assert_eq!(events.first().map(String::as_str), Some("pause"));
        assert_eq!(events.last().map(String::as_str), Some("resume"));
        assert!(events.contains(&"call:/downloadsV2/removeLinks".to_owned()));
        let snapshot = ctx.progress.snapshot();
        assert_eq!((snapshot.total, snapshot.done, snapshot.speed), (100, 100, 0));
    }
}
