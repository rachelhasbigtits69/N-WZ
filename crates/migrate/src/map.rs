//! One import of this bot's WZML-X documents into RMLX's store. `run`: the whole import; `Ctx`: its shared state;
//! `keep`, `save_legacy`: unmapped keys kept in `legacy` as `<source>/<id>`; `legacy_text`: Extended JSON; `specs`,
//! `int`: helpers.

mod chats;
pub(crate) mod files;
mod nzb;
mod rest;
pub(crate) mod rss;
pub(crate) mod settings;
pub(crate) mod streams;
mod tasks;
pub(crate) mod users;
mod value;

use std::collections::HashMap;
use std::sync::Arc;

use bson::{Bson, Document};
use rmlx_engine::access::auth::Auth;
use rmlx_engine::clock::SystemClock;
use rmlx_engine::config::settings::Config;
use rmlx_store::{Legacy, Store};
use rmlx_types::{SettingSpec, Settings};

pub(crate) use crate::source::id_text;
use crate::{Imported, Job, MigrateError, Report, Wzmlx};

pub(crate) type Specs = HashMap<String, SettingSpec>;

pub(crate) fn specs(list: &[SettingSpec]) -> Specs {
    list.iter().map(|spec| (spec.key.clone(), spec.clone())).collect()
}

pub(crate) fn int(value: Option<&Bson>) -> Option<i64> {
    match value? {
        Bson::Int32(n) => Some(i64::from(*n)),
        Bson::Int64(n) => Some(*n),
        Bson::String(text) => text.trim().parse().ok(),
        _ => None,
    }
}

pub(crate) struct Ctx {
    store: Arc<dyn Store>,
    config: Arc<Config>,
    specs: Specs,
    auth: Auth,
    report: Report,
    id: String,
    wz: Document,
}

impl Ctx {
    async fn keep(&mut self, source: &str, id: &str, doc: Document) -> Result<(), MigrateError> {
        if doc.is_empty() {
            return Ok(());
        }
        self.report.kept(source, doc.keys().map(String::as_str));
        self.save_legacy(source, id, doc).await
    }

    async fn save_legacy(&mut self, source: &str, id: &str, doc: Document) -> Result<(), MigrateError> {
        self.report.count("legacy documents");
        let keys = legacy_text(doc);
        Ok(self.store.save(&Legacy { source: source.into(), id: id.into(), keys }).await?)
    }
}

pub(crate) fn legacy_text(doc: Document) -> String {
    Bson::Document(doc).into_canonical_extjson().to_string()
}

pub(crate) async fn run(
    wzmlx: &Wzmlx,
    id: &str,
    store: Arc<dyn Store>,
    job: &Job<'_>,
) -> Result<Imported, MigrateError> {
    let layout = if id.starts_with("p_") { "partition" } else { "bot id, the layout before WZML-X 5e3455e" };
    let mut report = Report::new(format!("{layout} `{id}`"));
    let all = rmlx_types::settings();
    let specs = specs(&all);
    let deploy = wzmlx.settings("deployConfig", id).unwrap_or_default();
    let runtime = wzmlx.settings("config", id).unwrap_or_default();
    let mut wz = deploy.clone();
    wz.extend(runtime.clone());
    let (written, deploy_rest) = settings::config_toml(deploy, &specs, &mut report);
    let (toml, config_toml) = match job.toml {
        Some(toml) => {
            report.note("config.toml exists, so it is kept; settings.deployConfig isn't written to it".into());
            (toml.to_owned(), None)
        }
        None => {
            report.note("config.toml is written from settings.deployConfig, without the locked keys".into());
            (written.clone(), Some(written))
        }
    };
    let config = Arc::new(Config::load(Arc::clone(&store), all, &toml, job.env).await?);
    let auth = Auth::new(Arc::clone(&store), Arc::clone(&config) as Arc<dyn Settings>, Arc::new(SystemClock));
    let mut ctx = Ctx { store, config, specs, auth, report, id: id.to_owned(), wz };
    ctx.keep("settings.deployConfig", id, deploy_rest).await?;
    let rest = settings::overrides(&mut ctx, runtime).await?;
    ctx.keep("settings.config", id, rest).await?;
    settings::daemons(&mut ctx, wzmlx.settings("aria2c", id), wzmlx.settings("qbittorrent", id)).await?;
    files::import(&mut ctx, files::bot(wzmlx, id)).await?;
    nzb::import(&mut ctx, wzmlx.settings("nzb", id)).await?;
    for doc in wzmlx.docs(&format!("users.{id}")) {
        let mut doc = doc.clone();
        let Some(telegram) = int(doc.remove("_id").as_ref()) else { continue };
        if telegram < 0 {
            chats::import(&mut ctx, telegram, doc).await?;
        } else {
            users::import(&mut ctx, telegram, doc).await?;
        }
    }
    users::pm_users(&mut ctx, wzmlx.docs(&format!("pm_users.{id}"))).await?;
    tasks::import(&mut ctx, wzmlx.docs(&format!("tasks.{id}"))).await?;
    rest::import(&mut ctx, wzmlx).await?;
    Ok(Imported { report: ctx.report, config_toml })
}
