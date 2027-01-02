//! Moves collected packages to the download list and forces them. `run`: applies the `-n` rename, waits for the queue
//! slot and starts; `fixups`: renames over-long names and removes broken HLS links; `shorter`, `cut`: shorten names on
//! a char boundary; `rename`: keeps a single link's extension.

use std::time::Duration;

use rmlx_tools::files;
use rmlx_types::{DownloadJob, TaskCtx, TaskError};

use super::api::{Api, LinkQuery};
use super::collect::Collected;
use super::{failed, folder_packages, sleep};

pub(super) async fn run(
    api: &Api,
    job: &DownloadJob,
    ctx: &TaskCtx,
    waited: bool,
    folder: &str,
    collected: &Collected,
    mut packages: Vec<i64>,
) -> Result<Vec<i64>, TaskError> {
    if waited {
        packages = folder_packages(api, folder, false).await?;
        if packages.is_empty() {
            return Err(TaskError::failed("dl_jd.queue_removed", "Queue: This Download have been removed manually!"));
        }
    }
    if let Some(name) = job.opts.name.as_ref().filter(|name| **name != collected.name) {
        rename(api, folder, &packages, files::name(name)).await?;
    }
    let grabber = api.linkgrabber();
    grabber.move_to_downloadlist(&[], &packages).await.map_err(failed)?;
    sleep(ctx, Duration::from_millis(500)).await?;
    let mut down = folder_packages(api, folder, true).await?;
    if down.is_empty() {
        packages = folder_packages(api, folder, false).await?;
        if packages.is_empty() {
            return Err(TaskError::failed(
                "dl_jd.linkgrabber_removed",
                "Linkgrabber: This Download have been removed manually!",
            ));
        }
        grabber.move_to_downloadlist(&[], &packages).await.map_err(failed)?;
        sleep(ctx, Duration::from_millis(500)).await?;
        down = folder_packages(api, folder, true).await?;
    }
    if down.is_empty() {
        return Err(TaskError::failed(
            "dl_jd.list_removed",
            "Download List: This Download have been removed manually!",
        ));
    }
    api.downloads().force_download(&[], &down).await.map_err(failed)?;
    Ok(down)
}

pub(super) async fn fixups(api: &Api, ids: &[i64]) -> Result<(), TaskError> {
    let query = LinkQuery { package_uuids: ids.to_vec(), status: true, ..LinkQuery::default() };
    let links = api.downloads().query_links(&query).await.map_err(failed)?;
    let mut broken: Vec<i64> = Vec::new();
    let mut renamed = false;
    for link in links {
        if link.status == "Invalid download directory" {
            renamed = true;
            api.downloads().rename_link(link.uuid, &shorter(&link.name)).await.map_err(failed)?;
        } else if link.status == "HLS stream broken?" {
            broken.push(link.uuid);
        }
    }
    if !broken.is_empty() {
        api.downloads().remove_links(&broken, &[]).await.map_err(failed)?;
    }
    if renamed {
        api.downloads().force_download(&[], ids).await.map_err(failed)?;
    }
    Ok(())
}

fn shorter(name: &str) -> String {
    let Some((stem, ext)) = name.rsplit_once('.') else {
        return cut(name, 250).to_owned();
    };
    let whole = 250usize.saturating_sub(ext.len() + 1);
    format!("{}.{}", cut(stem, whole), ext)
}

fn cut(text: &str, max: usize) -> &str {
    let mut end = max.min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

async fn rename(api: &Api, folder: &str, packages: &[i64], name: String) -> Result<(), TaskError> {
    let grabber = api.linkgrabber();
    let query = LinkQuery { package_uuids: packages.to_vec(), name: true, ..LinkQuery::default() };
    let links = grabber.query_links(&query).await.map_err(failed)?;
    match links.as_slice() {
        [link] => {
            let ext = link.name.rsplit_once('.').map(|(_, ext)| ext).unwrap_or_default();
            let mut new = name.clone();
            if !ext.is_empty() && !new.to_lowercase().ends_with(&format!(".{}", ext.to_lowercase())) {
                new = format!("{name}.{ext}");
            }
            grabber.rename_link(link.uuid, &new).await.map_err(failed)?;
        }
        _ => {
            for &id in packages {
                grabber.rename_package(id, &name).await.map_err(failed)?;
                grabber.set_download_directory(&format!("{folder}/{name}"), &[id]).await.map_err(failed)?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use rmlx_testkit::Env;
    use rmlx_types::{DownloadJob, Downloader, Source, Start, TaskError, TaskOptions};
    use serde_json::json;

    use super::{fixups, run};
    use crate::download::api::Api;
    use crate::download::collect::Collected;
    use crate::download::testing::Fake;
    use crate::download::{Jd, in_folder, task_folder};

    fn job(name: Option<&str>) -> DownloadJob {
        DownloadJob {
            opts: TaskOptions { name: name.map(str::to_owned), ..TaskOptions::default() },
            ..DownloadJob::owner(Source::DlcFile(b"dlc".to_vec()))
        }
    }

    fn collected() -> Collected {
        Collected { name: "pkg".to_owned(), size: 300, packages: vec![1] }
    }

    #[test]
    fn a_sibling_folder_is_not_the_task_folder() {
        assert!(in_folder("/d/123", "/d/123"));
        assert!(in_folder("/d/123/4", "/d/123"));
        assert!(!in_folder("/d/123x", "/d/123"));
    }

    #[tokio::test(start_paused = true)]
    async fn b_a_package_never_in_the_download_list_fails_with_wzml_xs_text() {
        let fake = Fake::start();
        fake.answer("/linkgrabberv2/queryPackages", json!([{ "uuid": 1, "saveTo": "/down/1" }]));
        fake.answer("/downloadsV2/queryPackages", json!([]));
        let api = Api::connect(fake.port).unwrap();
        let env = Env::start().await.unwrap();

        let error = run(&api, &job(None), &env.ctx(), true, "/down/1", &collected(), vec![1]).await.unwrap_err();

        assert_eq!(
            error,
            TaskError::failed("dl_jd.list_removed", "Download List: This Download have been removed manually!")
        );
        assert_eq!(fake.calls("/linkgrabberv2/moveToDownloadlist").len(), 2);
    }

    #[tokio::test(start_paused = true)]
    async fn c_a_single_link_keeps_its_extension_when_renamed() {
        let fake = Fake::start();
        fake.answer("/linkgrabberv2/queryLinks", json!([{ "uuid": 5, "name": "a.mkv" }]));
        fake.answer("/linkgrabberv2/queryPackages", json!([{ "uuid": 1, "saveTo": "/down/1" }]));
        fake.answer("/downloadsV2/queryPackages", json!([{ "uuid": 1, "saveTo": "/down/1" }]));
        let api = Api::connect(fake.port).unwrap();
        let env = Env::start().await.unwrap();

        let down = run(&api, &job(Some("new")), &env.ctx(), false, "/down/1", &collected(), vec![1]).await.unwrap();

        assert_eq!(down, vec![1]);
        let params = &fake.calls("/linkgrabberv2/renameLink")[0]["params"];
        assert_eq!(params[0].as_i64(), Some(5));
        assert_eq!(params[1].as_str(), Some("new.mkv"));
        assert!(fake.calls("/linkgrabberv2/renamePackage").is_empty());
        assert!(fake.calls("/linkgrabberv2/setDownloadDirectory").is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn d_a_queued_task_moves_at_its_slot_and_is_cleaned_up() {
        let fake = Fake::start();
        let env = Env::start().await.unwrap();
        let ctx = env.ctx();
        let folder = task_folder(&ctx.folder);
        fake.answer("/config/get", json!("/dl"));
        fake.answer("/downloadsV2/queryPackages", json!([]));
        fake.answer("/downloadsV2/queryPackages", json!([{ "uuid": 1, "saveTo": folder }]));
        fake.answer("/linkgrabberv2/isCollecting", json!(false));
        fake.answer(
            "/linkgrabberv2/queryPackages",
            json!([{ "uuid": 1, "name": "pkg", "saveTo": "/dl/pkg", "bytesTotal": 300, "onlineCount": 1 }]),
        );
        fake.answer("/linkgrabberv2/queryPackages", json!([{ "uuid": 1, "saveTo": folder }]));
        let jd = Jd::fixed(fake.port, false);
        let job = DownloadJob { start: Start::default(), ..job(None) };

        let drive = async {
            fake.wait_called("/linkgrabberv2/setDownloadDirectory").await;
            tokio::time::sleep(Duration::from_millis(50)).await;
            assert!(fake.calls("/linkgrabberv2/moveToDownloadlist").is_empty(), "moved before its slot");
            job.start.release();
            fake.wait_called("/downloadsV2/forceDownload").await;
        };
        let (out, ()) = tokio::join!(jd.download(&job, &ctx), drive);

        assert!(matches!(out, Err(TaskError::Failed { key, .. }) if key == "dl_jd.failed"));
        assert_eq!(fake.calls("/linkgrabberv2/moveToDownloadlist").len(), 1);
        let removed = |path: &str| {
            let params = &fake.calls(path)[0]["params"];
            (params[0].to_string(), params[1].to_string())
        };
        assert_eq!(removed("/linkgrabberv2/removeLinks"), ("[]".to_owned(), "[1]".to_owned()));
        assert_eq!(removed("/downloadsV2/removeLinks"), ("[]".to_owned(), "[1]".to_owned()));
    }

    #[tokio::test]
    async fn e_an_invalid_directory_is_renamed_shorter_and_a_broken_hls_link_removed() {
        let fake = Fake::start();
        let dots = "a".repeat(260);
        let wide = "é".repeat(124);
        let none = "b".repeat(260);
        fake.answer(
            "/downloadsV2/queryLinks",
            json!([
                { "uuid": 1, "name": format!("{dots}.mkv"), "status": "Invalid download directory" },
                { "uuid": 2, "name": format!("{wide}.ts"), "status": "Invalid download directory" },
                { "uuid": 3, "name": none, "status": "Invalid download directory" },
                { "uuid": 4, "name": "stream.m3u8", "status": "HLS stream broken?" },
            ]),
        );
        let api = Api::connect(fake.port).unwrap();

        fixups(&api, &[7]).await.unwrap();

        let asked = &fake.calls("/downloadsV2/queryLinks")[0]["params"][0];
        assert_eq!(asked["packageUUIDs"], json!([7]));
        assert_eq!(asked["status"], json!(true));
        let renamed =
            |call: usize| fake.calls("/downloadsV2/renameLink")[call]["params"][1].as_str().unwrap().to_owned();
        assert_eq!((renamed(0).len(), renamed(1).len(), renamed(2).len()), (250, 249, 250));
        assert!(renamed(1).ends_with("é.ts"));
        let removed = &fake.calls("/downloadsV2/removeLinks")[0]["params"];
        assert_eq!(*removed, json!([[4], []]));
        let forced = &fake.calls("/downloadsV2/forceDownload")[0]["params"];
        assert_eq!(*forced, json!([[], [7]]));
    }
}
