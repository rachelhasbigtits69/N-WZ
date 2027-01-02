//! Adds a link or `.dlc` container after clearing leftovers. `add`: checks first, refusing private-address links and
//! oversized containers before the API is touched.

use rmlx_net::{Url, check_link};
use rmlx_types::{DownloadJob, Source, TaskError};

use super::api::linkgrabber::AddLinks;
use super::api::{Api, PackageQuery};
use super::failed;

const MAX_DLC: usize = 1024 * 1024;

enum ToAdd<'a> {
    Links(&'a str),
    Dlc(&'a [u8]),
}

pub(super) async fn add(api: &Api, job: &DownloadJob, running: bool, allow_private: bool) -> Result<String, TaskError> {
    let to_add = match &job.source {
        Source::Url(link) => {
            let url = Url::parse(link.expose()).map_err(|_| TaskError::failed("dl_jd.bad_link", "not a URL"))?;
            check_link(&url, job.role, allow_private).await.map_err(|refused| {
                let reason = refused.to_string();
                TaskError::with_args("dl_jd.refused", &[("reason", &reason)], reason.clone())
            })?;
            ToAdd::Links(link.expose())
        }
        Source::DlcFile(bytes) if bytes.len() > MAX_DLC => {
            let size = bytes.len();
            return Err(TaskError::failed("dl_jd.dlc_too_big", format!("{size} bytes")));
        }
        Source::DlcFile(bytes) => ToAdd::Dlc(bytes),
        _ => {
            let msg = "not a link or .dlc container".to_owned();
            return Err(TaskError::with_args("dl_jd.failed", &[("error", &msg)], msg.clone()));
        }
    };
    let folder = format!("{}/", api.default_download_folder().await.map_err(failed)?.trim_end_matches('/'));
    if running {
        let leftovers: Vec<i64> = api
            .linkgrabber()
            .query_packages(&PackageQuery { save_to: true, ..PackageQuery::default() })
            .await
            .map_err(failed)?
            .into_iter()
            .filter(|package| package.save_to.starts_with(&folder))
            .map(|package| package.uuid)
            .collect();
        if !leftovers.is_empty() {
            api.linkgrabber().remove_links(&[], &leftovers).await.map_err(failed)?;
        }
    } else {
        api.linkgrabber().clear_list().await.map_err(failed)?;
        let leftovers: Vec<i64> = api
            .downloads()
            .query_packages(&PackageQuery::default())
            .await
            .map_err(failed)?
            .into_iter()
            .map(|package| package.uuid)
            .collect();
        if !leftovers.is_empty() {
            api.downloads().remove_links(&[], &leftovers).await.map_err(failed)?;
        }
    }
    match to_add {
        ToAdd::Links(link) => {
            api.linkgrabber()
                .add_links(AddLinks {
                    links: link.to_owned(),
                    deep_decrypt: true,
                    auto_extract: false,
                    overwrite_packagizer_rules: job.opts.join,
                })
                .await
                .map_err(failed)?;
        }
        ToAdd::Dlc(bytes) => api.linkgrabber().add_dlc(bytes).await.map_err(failed)?,
    }
    Ok(folder)
}

#[cfg(test)]
mod tests {
    use base64::Engine as _;
    use serde_json::json;

    use rmlx_types::{DownloadJob, Role, Secret, Source, TaskError};

    use super::{MAX_DLC, add};
    use crate::download::api::Api;
    use crate::download::testing::Fake;

    fn job(source: Source) -> DownloadJob {
        DownloadJob { role: Role::User, ..DownloadJob::owner(source) }
    }

    #[tokio::test]
    async fn a_dlc_with_nothing_running_clears_both_lists_then_adds_one_container() {
        let fake = Fake::start();
        fake.answer("/config/get", json!("/dl"));
        fake.answer("/downloadsV2/queryPackages", json!([{ "uuid": 9, "name": "leftover" }]));
        let api = Api::connect(fake.port).unwrap();

        let folder = add(&api, &job(Source::DlcFile(b"dlc-bytes".to_vec())), false, false).await.unwrap();

        assert_eq!(folder, "/dl/");
        assert!(fake.calls("/linkgrabberv2/addLinks").is_empty());
        let calls = fake.calls("/linkgrabberv2/addContainer");
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0]["params"][0].as_str(), Some("DLC"));
        let b64 = base64::engine::general_purpose::STANDARD.encode(b"dlc-bytes");
        assert_eq!(calls[0]["params"][1].as_str(), Some(format!("data:;base64,{b64}").as_str()));
        let params = &fake.calls("/downloadsV2/removeLinks")[0]["params"];
        assert_eq!(params[0], json!([]));
        assert_eq!(params[1], json!([9]));
        let rid = |path: &str| fake.calls(path)[0]["rid"].as_u64();
        assert_eq!(rid("/config/get"), Some(1));
        assert_eq!(rid("/linkgrabberv2/clearList"), Some(2));
        assert_eq!(rid("/downloadsV2/queryPackages"), Some(3));
        assert_eq!(rid("/linkgrabberv2/addContainer"), Some(5));
    }

    #[tokio::test]
    async fn b_with_one_running_only_this_folders_leftovers_go() {
        let fake = Fake::start();
        fake.answer("/config/get", json!("/dl/default"));
        fake.answer(
            "/linkgrabberv2/queryPackages",
            json!([
                { "uuid": 11, "saveTo": "/dl/default/a" },
                { "uuid": 12, "saveTo": "/dl/other/b" },
            ]),
        );
        let api = Api::connect(fake.port).unwrap();

        let folder = add(&api, &job(Source::DlcFile(b"dlc".to_vec())), true, false).await.unwrap();

        assert_eq!(folder, "/dl/default/");
        assert!(fake.calls("/linkgrabberv2/clearList").is_empty());
        assert!(fake.calls("/downloadsV2/queryPackages").is_empty());
        let params = &fake.calls("/linkgrabberv2/removeLinks")[0]["params"];
        assert_eq!(params[0], json!([]));
        assert_eq!(params[1], json!([11]));
        assert_eq!(fake.calls("/linkgrabberv2/addContainer").len(), 1);
    }

    #[tokio::test]
    async fn c_private_links_and_oversized_containers_never_reach_the_api() {
        let fake = Fake::start();
        let api = Api::connect(fake.port).unwrap();

        let refused =
            add(&api, &job(Source::Url(Secret::new("http://127.0.0.1/x"))), false, false).await.err().unwrap();
        let reason = "127.0.0.1 is a private or reserved address";
        assert_eq!(refused, TaskError::with_args("dl_jd.refused", &[("reason", reason)], reason));

        let big = add(&api, &job(Source::DlcFile(vec![0; 2 * MAX_DLC])), false, false).await.err().unwrap();
        assert_eq!(big, TaskError::failed("dl_jd.dlc_too_big", format!("{} bytes", 2 * MAX_DLC)));

        assert_eq!(fake.total(), 0);
    }
}
