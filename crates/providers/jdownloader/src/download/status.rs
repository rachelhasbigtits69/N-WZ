//! Reads the JDownloader download list into task progress. `poll`: one combined `Info` for the task's packages,
//! keeping the old one on errors; `single`, `combined`: merge package fields; `report`: writes progress and status;
//! `stage`: the status word shown.

use std::time::Instant;

use rmlx_types::TaskCtx;

use super::api::{Api, Package, PackageQuery};

#[derive(Debug, Clone)]
pub(super) struct Info {
    pub(super) name: String,
    pub(super) status: String,
    pub(super) speed: u64,
    pub(super) eta: u64,
    pub(super) bytes_loaded: u64,
    pub(super) bytes_total: u64,
    pub(super) last_update: Instant,
}

impl Default for Info {
    fn default() -> Self {
        Self {
            name: String::new(),
            status: String::new(),
            speed: 0,
            eta: 0,
            bytes_loaded: 0,
            bytes_total: 0,
            last_update: Instant::now(),
        }
    }
}

pub(super) async fn poll(api: &Api, ids: &[i64], old: &Info) -> Info {
    let query = PackageQuery {
        bytes_loaded: true,
        bytes_total: true,
        enabled: true,
        package_uuids: ids.to_vec(),
        max_results: Some(-1),
        running: true,
        speed: true,
        eta: true,
        status: true,
        hosts: true,
        ..PackageQuery::default()
    };
    let packages = match api.downloads().query_packages(&query).await {
        Ok(packages) => packages,
        Err(error) => {
            tracing::warn!(%error, "JDownloader's status query failed");
            return old.clone();
        }
    };
    match packages.len() {
        0 => old.clone(),
        1 => single(&packages[0]),
        _ => combined(&packages, old),
    }
}

fn single(package: &Package) -> Info {
    Info {
        name: package.name.clone(),
        status: package.status.clone(),
        speed: package.speed,
        eta: u64::try_from(package.eta).unwrap_or(0),
        bytes_loaded: package.bytes_loaded,
        bytes_total: package.bytes_total,
        last_update: Instant::now(),
    }
}

fn combined(packages: &[Package], old: &Info) -> Info {
    let mut info = Info {
        name: packages[0].name.clone(),
        status: String::new(),
        speed: 0,
        eta: 0,
        bytes_loaded: 0,
        bytes_total: 0,
        last_update: Instant::now(),
    };
    for package in packages {
        if !package.enabled {
            continue;
        }
        if !package.status.is_empty() && !package.status.eq_ignore_ascii_case("finished") {
            info.status.clone_from(&package.status);
        }
        info.bytes_loaded += package.bytes_loaded;
        info.bytes_total += package.bytes_total;
        info.speed += package.speed;
    }
    if info.speed == 0 {
        let elapsed = old.last_update.elapsed().as_millis();
        if elapsed > 0 {
            let moved = info.bytes_loaded.saturating_sub(old.bytes_loaded).saturating_mul(1000);
            info.speed = moved / u64::try_from(elapsed).unwrap_or(u64::MAX);
        }
    }
    info.eta = info.bytes_total.saturating_sub(info.bytes_loaded).checked_div(info.speed).unwrap_or(0);
    info
}

pub(super) fn report(ctx: &TaskCtx, info: &Info) {
    if info.bytes_total > 0 {
        ctx.progress.set_total(info.bytes_total);
    }
    ctx.progress.set_done(info.bytes_loaded);
    ctx.progress.set_speed(info.speed);
    ctx.progress.update_detail(|d| {
        d.name.clone_from(&info.name);
        d.engine = "JDownloader v2".to_owned();
        d.stage = stage(info);
    });
}

fn stage(info: &Info) -> String {
    if info.status.is_empty() {
        return (if info.bytes_loaded == 0 { "QueueDl" } else { "Download" }).to_owned();
    }
    let state = capitalize(&info.status);
    if state.eq_ignore_ascii_case("Jdlimit") { "QueueDl".to_owned() } else { state }
}

fn capitalize(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + &chars.as_str().to_lowercase(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use rmlx_testkit::Env;
    use serde_json::json;

    use super::{Info, poll, report, stage};
    use crate::download::api::Api;
    use crate::download::testing::Fake;

    fn info() -> Info {
        Info {
            name: String::new(),
            status: String::new(),
            speed: 0,
            eta: 0,
            bytes_loaded: 20,
            bytes_total: 0,
            last_update: std::time::Instant::now(),
        }
    }

    #[tokio::test]
    async fn a_two_enabled_packages_are_summed_into_one_status() {
        let fake = Fake::start();
        fake.answer(
            "/downloadsV2/queryPackages",
            json!([
                { "uuid": 1, "name": "pkg", "hosts": "host.one", "enabled": true, "status": "downloading",
                  "bytesLoaded": 100, "bytesTotal": 300, "speed": 50, "eta": 4 },
                { "uuid": 2, "name": "pkg2", "hosts": "host.two", "enabled": true, "status": "finished",
                  "bytesLoaded": 50, "bytesTotal": 100, "speed": 30, "eta": 1 },
                { "uuid": 3, "enabled": false, "status": "skipped", "bytesLoaded": 1000, "bytesTotal": 5000,
                  "speed": 999, "eta": 99 },
            ]),
        );
        let api = Api::connect(fake.port).unwrap();
        let old = info();

        let info = poll(&api, &[1, 2, 3], &old).await;

        assert_eq!((info.name.as_str(), info.status.as_str()), ("pkg", "downloading"));
        assert_eq!((info.bytes_loaded, info.bytes_total, info.speed, info.eta), (150, 400, 80, 3));
        let sent = &fake.calls("/downloadsV2/queryPackages")[0]["params"][0];
        assert_eq!(sent["packageUUIDs"], json!([1, 2, 3]));
        assert_eq!(sent["maxResults"], json!(-1));
        assert_eq!(sent["bytesLoaded"], json!(true));
    }

    #[tokio::test]
    async fn b_a_failed_query_keeps_the_old_info() {
        let fake = Fake::start();
        fake.fail("/downloadsV2/queryPackages", "UNKNOWN");
        let api = Api::connect(fake.port).unwrap();

        let kept = poll(&api, &[], &info()).await;
        assert_eq!(kept.bytes_loaded, 20);
    }

    #[tokio::test]
    async fn c_jdlimit_is_queued_and_an_empty_state_downloading_once_moved() {
        let env = Env::start().await.unwrap();
        let ctx = env.ctx();
        let mut info = info();
        info.status = "Jdlimit".to_owned();
        info.bytes_total = 300;

        report(&ctx, &info);

        let snapshot = ctx.progress.snapshot();
        assert_eq!((snapshot.total, snapshot.done, snapshot.speed), (300, 20, 0));
        assert_eq!((snapshot.detail.name.as_str(), snapshot.detail.engine.as_str()), ("", "JDownloader v2"));
        assert_eq!(snapshot.detail.stage, "QueueDl");

        info.status = String::new();
        info.bytes_loaded = 100;
        assert_eq!(stage(&info), "Download");
        info.status = "extracting".to_owned();
        assert_eq!(stage(&info), "Extracting");
    }
}
