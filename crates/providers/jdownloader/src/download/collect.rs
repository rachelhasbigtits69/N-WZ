//! Collects what was added to the JDownloader linkgrabber. `collect`: waits for online links, removes offline ones,
//! moves packages into the task folder; `normal`: rejects save folders that would escape the task folder; `trim_path`:
//! cuts each path component to 255 bytes.

use std::time::Duration;

use tokio::time::{Instant, sleep};

use rmlx_types::TaskError;

use super::api::{Api, LinkQuery, PackageQuery};
use super::failed;

const MAX_COMPONENT: usize = 255;
const MAX_PACKAGES: usize = 1000;

#[derive(Debug)]
pub(super) struct Collected {
    pub(super) name: String,
    pub(super) size: u64,
    pub(super) packages: Vec<i64>,
}

pub(super) async fn collect(api: &Api, default_path: &str, folder: &str) -> Result<Collected, TaskError> {
    let grabber = api.linkgrabber();
    sleep(Duration::from_secs(1)).await;
    while grabber.is_collecting().await.map_err(failed)? {
        sleep(Duration::from_millis(500)).await;
    }

    let query = PackageQuery {
        bytes_total: true,
        save_to: true,
        available_online_count: true,
        available_offline_count: true,
        available_temp_unknown_count: true,
        available_unknown_count: true,
        ..PackageQuery::default()
    };
    let mut online: Vec<i64> = Vec::new();
    let mut corrupted: Vec<i64> = Vec::new();
    let mut name = String::new();
    let mut error = String::new();
    let mut size = 0;
    let mut remove_unknown = false;
    let deadline = Instant::now() + Duration::from_secs(90);
    while Instant::now() < deadline {
        let packages = grabber.query_packages(&query).await.map_err(failed)?;
        if packages.len() > MAX_PACKAGES {
            let all: Vec<i64> = packages.iter().map(|package| package.uuid).collect();
            grabber.remove_links(&[], &all).await.map_err(failed)?;
            return Err(TaskError::failed("dl_jd.too_many", format!("{} packages", packages.len())));
        }
        if online.is_empty() && !corrupted.is_empty() && !error.is_empty() {
            grabber.remove_links(&[], &corrupted).await.map_err(failed)?;
            return Err(TaskError::with_args("dl_jd.package", &[("name", &error)], error.clone()));
        }
        for package in &packages {
            if package.online_count == 0 {
                error = package.name.clone();
                corrupted.push(package.uuid);
                continue;
            }
            if package.temp_unknown_count > 0 || package.unknown_count > 0 || package.offline_count > 0 {
                remove_unknown = true;
            }
            size += package.bytes_total;
            online.push(package.uuid);
            if name.is_empty() {
                name = package.name.replace('/', "");
            }
            if let Some(rest) = package.save_to.strip_prefix(default_path) {
                if !normal(rest) {
                    let mut seen = corrupted.clone();
                    seen.extend_from_slice(&online);
                    grabber.remove_links(&[], &seen).await.map_err(failed)?;
                    return Err(failed("a package names a folder outside the task folder"));
                }
                let dir = format!("{folder}/{}", trim_path(rest));
                grabber.set_download_directory(&dir, &[package.uuid]).await.map_err(failed)?;
            }
        }
        if !online.is_empty() {
            break;
        }
        sleep(Duration::from_millis(500)).await;
    }
    if online.is_empty() {
        if !corrupted.is_empty() {
            grabber.remove_links(&[], &corrupted).await.map_err(failed)?;
        }
        return Err(if name.is_empty() {
            TaskError::failed("dl_jd.not_added", "no online link in 90 s")
        } else {
            TaskError::with_args("dl_jd.package", &[("name", &name)], name.clone())
        });
    }

    let mut corrupted_links: Vec<i64> = Vec::new();
    if remove_unknown {
        let query = LinkQuery { package_uuids: online.clone(), availability: true, ..LinkQuery::default() };
        corrupted_links = grabber
            .query_links(&query)
            .await
            .map_err(failed)?
            .iter()
            .filter(|link| !link.availability.eq_ignore_ascii_case("online"))
            .map(|link| link.uuid)
            .collect();
    }
    if !corrupted.is_empty() || !corrupted_links.is_empty() {
        grabber.remove_links(&corrupted_links, &corrupted).await.map_err(failed)?;
    }
    Ok(Collected { name, size, packages: online })
}

fn normal(rest: &str) -> bool {
    rest.is_empty()
        || rest.split('/').all(|component| !component.is_empty() && component != ".." && !component.contains(':'))
}

fn trim_path(rest: &str) -> String {
    rest.split('/').map(trim_component).collect::<Vec<_>>().join("/")
}

fn trim_component(component: &str) -> &str {
    if component.len() <= MAX_COMPONENT {
        return component;
    }
    let mut end = MAX_COMPONENT;
    while !component.is_char_boundary(end) {
        end -= 1;
    }
    &component[..end]
}

#[cfg(test)]
mod tests {
    use rmlx_types::TaskError;
    use serde_json::json;

    use super::collect;
    use crate::download::api::Api;
    use crate::download::testing::Fake;

    fn fake(packages: serde_json::Value) -> (Fake, Api) {
        let fake = Fake::start();
        fake.answer("/linkgrabberv2/isCollecting", json!(false));
        fake.answer("/linkgrabberv2/queryPackages", packages);
        let api = Api::connect(fake.port).unwrap();
        (fake, api)
    }

    #[tokio::test(start_paused = true)]
    async fn a_offline_packages_go_and_only_the_online_ones_count() {
        let (fake, api) = fake(json!([
            { "uuid": 1, "name": "good", "saveTo": "/dl/good", "bytesTotal": 500, "onlineCount": 3 },
            { "uuid": 2, "name": "gone", "saveTo": "/dl/gone", "bytesTotal": 700, "onlineCount": 0 },
        ]));

        let collected = collect(&api, "/dl/", "/down/1").await.unwrap();

        assert_eq!(collected.name, "good");
        assert_eq!(collected.size, 500);
        assert_eq!(collected.packages, vec![1]);
        assert_eq!(fake.removed(), [("[]".to_owned(), "[2]".to_owned())]);
        let calls = fake.calls("/linkgrabberv2/setDownloadDirectory");
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0]["params"][0].as_str(), Some("/down/1/good"));
        assert_eq!(calls[0]["params"][1], json!([1]));
    }

    #[tokio::test(start_paused = true)]
    async fn b_no_online_link_fails_with_the_packages_name_and_removes_it() {
        let (fake, api) = fake(json!([{ "uuid": 5, "name": "lost", "saveTo": "/dl/lost", "onlineCount": 0 }]));

        let error = collect(&api, "/dl/", "/down/1").await.err().unwrap();

        assert_eq!(error, TaskError::with_args("dl_jd.package", &[("name", "lost")], "lost"));
        assert_eq!(fake.removed(), [("[]".to_owned(), "[5]".to_owned())]);
    }

    #[tokio::test(start_paused = true)]
    async fn c_nothing_added_for_90_s_fails_with_not_added() {
        let (fake, api) = fake(json!([]));

        let error = collect(&api, "/dl/", "/down/1").await.err().unwrap();

        assert_eq!(error, TaskError::failed("dl_jd.not_added", "no online link in 90 s"));
        assert!(fake.removed().is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn d_a_package_naming_a_folder_outside_the_task_folder_is_refused() {
        let (fake, api) =
            fake(json!([{ "uuid": 9, "name": "evil", "saveTo": "/dl/../../etc", "onlineCount": 2, "bytesTotal": 10 }]));

        let error = collect(&api, "/dl/", "/down/1").await.err().unwrap();

        let refusal = "a package names a folder outside the task folder";
        assert_eq!(error, TaskError::with_args("dl_jd.failed", &[("error", refusal)], refusal));
        assert!(fake.calls("/linkgrabberv2/setDownloadDirectory").is_empty());
        assert_eq!(fake.removed(), [("[]".to_owned(), "[9]".to_owned())]);
    }

    #[cfg(windows)]
    #[tokio::test(start_paused = true)]
    async fn e_windows_folders_are_moved_into_the_task_folder_and_found_there() {
        let (fake, api) = fake(json!([
            { "uuid": 1, "name": "pkg", "saveTo": r"E:\Downloads\pkg\sub", "bytesTotal": 500, "onlineCount": 1 }
        ]));
        fake.answer("/config/get", json!(r"E:\Downloads"));
        fake.answer("/downloadsV2/queryPackages", json!([{ "uuid": 1, "saveTo": r"D:\my bot\1\pkg\sub" }]));

        let job = rmlx_types::DownloadJob::owner(rmlx_types::Source::DlcFile(b"dlc".to_vec()));
        let default = crate::download::add::add(&api, &job, true, false).await.unwrap();
        collect(&api, &default, "D:/my bot/1").await.unwrap();

        let calls = fake.calls("/linkgrabberv2/setDownloadDirectory");
        assert_eq!(calls[0]["params"], json!(["D:/my bot/1/pkg/sub", [1]]));
        assert_eq!(crate::download::folder_packages(&api, "D:/my bot/1", true).await.unwrap(), [1]);
    }
}
