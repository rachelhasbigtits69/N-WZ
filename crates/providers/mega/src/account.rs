//! The account panel for the caller's own MEGA account, never the bot's. `details`: logs in and lists usage, each
//! request limited to 5 s (`step`); `rows`, `percent`, `date`: format the panel.

use std::future::Future;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use mega_rs::{AccountDetails, Error};
use rmlx_tools::Host;
use rmlx_types::{Account, Provider, Settings, TaskError, readable};

use crate::session::{self, Session, end};
use crate::upload::no_account;

struct MegaAccount {
    data: PathBuf,
    next: AtomicU64,
}

pub(crate) fn account(host: &Host) -> Arc<dyn Account> {
    Arc::new(MegaAccount { data: host.data.join("mega"), next: AtomicU64::new(0) })
}

impl Provider for MegaAccount {
    fn id(&self) -> &str {
        "mega"
    }
}

#[async_trait]
impl Account for MegaAccount {
    async fn details(&self, settings: &dyn Settings) -> Result<Vec<(String, String)>, TaskError> {
        let (email, password) = session::account(|key| settings.own_value(key)).ok_or_else(no_account)?;
        let name = format!("panel-{}", self.next.fetch_add(1, Ordering::Relaxed));
        let session = Session::open(&self.data, &name).await?;
        let got = async {
            let api = session.api()?;
            step("login", api.login(&email, password.expose())).await?;
            step("fetchNodes", api.fetch_nodes()).await?;
            step("getAccountDetails", api.account_details()).await
        }
        .await;
        end(session, true).await;
        Ok(rows(&email, &got?))
    }
}

async fn step<T>(name: &str, request: impl Future<Output = Result<T, Error>>) -> Result<T, TaskError> {
    match tokio::time::timeout(Duration::from_secs(5), request).await {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(e)) => {
            let words = session::words(&e);
            Err(TaskError::with_args("tg_mega.step_failed", &[("step", name), ("error", &words)], e.to_string()))
        }
        Err(_) => Err(TaskError::with_args("tg_mega.timed_out", &[("step", name)], "no answer in 5 s")),
    }
}

fn rows(email: &str, info: &AccountDetails) -> Vec<(String, String)> {
    let level = match info.pro_level {
        0 => "Free".to_owned(),
        1 => "Pro I".to_owned(),
        2 => "Pro II".to_owned(),
        3 => "Pro III".to_owned(),
        4 => "Lite".to_owned(),
        n => format!("Level {n}"),
    };
    let mut rows = vec![("Email".to_owned(), email.to_owned()), ("Account Type".to_owned(), level)];
    if info.pro_expiration > 0 {
        rows.push(("Pro Expires".into(), date(info.pro_expiration)));
    }
    let share =
        |used: u64, max: u64| format!("{} / {} ({:?}%)", readable::size(used), readable::size(max), percent(used, max));
    rows.push(("Storage".into(), share(info.storage_used, info.storage_max)));
    let transfer = if info.transfer_max > 0 {
        share(info.transfer_used, info.transfer_max)
    } else {
        format!("{} / Unlimited", readable::size(info.transfer_used))
    };
    rows.push(("Transfer".into(), transfer));
    rows.push(("Files".into(), info.files.to_string()));
    rows.push(("Folders".into(), info.folders.to_string()));
    rows
}

fn percent(used: u64, max: u64) -> f64 {
    (used as f64 / max.max(1) as f64 * 10_000.0).round() / 100.0
}

fn date(seconds: i64) -> String {
    let days = seconds.div_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

#[cfg(test)]
mod tests {
    use mega_rs::AccountDetails;

    use super::rows;

    #[test]
    fn the_panel_reads_as_wzml_x_writes_it() {
        let gib = 1 << 30;
        let info = AccountDetails {
            storage_used: gib,
            storage_max: 8 * gib,
            transfer_used: 0,
            transfer_max: 0,
            pro_level: 1,
            pro_expiration: 1_798_761_600,
            files: 12,
            folders: 3,
        };
        let text: Vec<String> = rows("me@example.com", &info).into_iter().map(|(k, v)| format!("{k} → {v}")).collect();
        assert_eq!(
            text,
            [
                "Email → me@example.com",
                "Account Type → Pro I",
                "Pro Expires → 2027-01-01",
                "Storage → 1 GB / 8 GB (12.5%)",
                "Transfer → 0 B / Unlimited",
                "Files → 12",
                "Folders → 3",
            ]
        );
    }
}
