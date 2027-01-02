//! What the bot reads before assembly: `config.toml`, environment, store, settings. `Inputs`: locked keys, read here
//! and never from the database; `store`, `open`: open and import on first start; `migrate`: the subcommand; `parse`:
//! errors never quote the secret file; `early`: environment first; `database`: one per bot.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::{env, fs, io};

use anyhow::Context;
use rmlx_engine::config::settings::Config;
use rmlx_store::{MasterKey, Store};
use rmlx_types::settings;
use tracing::{info, warn};

use crate::{CONFIG, migrate};

pub struct Inputs {
    toml: String,
    file: toml::Table,
    pub env: HashMap<String, String>,
    url: Option<String>,
    pub token: Option<String>,
}

impl Inputs {
    pub fn read() -> anyhow::Result<Self> {
        let toml = match fs::read_to_string(CONFIG) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
            read => read.with_context(|| CONFIG)?,
        };
        let env: HashMap<String, String> =
            env::vars_os().filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?))).collect();
        let file = parse(&toml)?;
        let (url, token) = (early(&env, &file, "DATABASE_URL"), early(&env, &file, "BOT_TOKEN"));
        Ok(Self { toml, file, env, url, token })
    }

    pub fn master_key(&self) -> anyhow::Result<Option<MasterKey>> {
        let master = early(&self.env, &self.file, "MASTER_KEY").map(|key| MasterKey::parse(&key)).transpose()?;
        if master.is_none() {
            warn!("MASTER_KEY isn't set: secrets and plugin approvals are stored unencrypted");
        }
        Ok(master)
    }

    pub fn tool_paths(&self) -> BTreeMap<String, PathBuf> {
        let tools = self.file.get("tools").and_then(toml::Value::as_table).into_iter().flatten();
        tools.filter_map(|(name, path)| Some((name.clone(), std::path::absolute(path.as_str()?).ok()?))).collect()
    }

    fn start<'a>(&'a self, data: &'a Path) -> migrate::Start<'a> {
        migrate::Start {
            data,
            config: Path::new(CONFIG),
            toml: &self.toml,
            url: self.url.as_deref(),
            token: self.token.as_deref(),
            env: &self.env,
        }
    }

    async fn store(&self, data: &Path, master: Option<MasterKey>) -> anyhow::Result<Arc<dyn Store>> {
        let name = database(self.token.as_deref());
        rmlx_store::open_sealed(data, self.url.as_deref(), &name, master).await.context("opening the store")
    }
}

pub async fn migrate(
    data: &Path,
    inputs: &Inputs,
    master: Option<MasterKey>,
    flags: migrate::Flags,
) -> anyhow::Result<ExitCode> {
    let store = if flags.dry_run { None } else { Some(inputs.store(data, master).await?) };
    migrate::command(flags, &inputs.start(data), store).await
}

pub async fn open(
    data: &Path,
    inputs: &Inputs,
    master: Option<MasterKey>,
) -> anyhow::Result<(Arc<dyn Store>, Arc<Config>)> {
    let store = inputs.store(data, master).await?;
    info!(mode = ?store.mode(), "store opened");
    let toml = migrate::on_start(&inputs.start(data), &store).await.context("importing WZML-X's data")?;
    let config = Config::load(Arc::clone(&store), settings(), &toml, &inputs.env).await?.with_file(CONFIG);
    match rmlx_migrate::adopt(&config, &*store, &settings()).await {
        Ok(adopted) => adopted.iter().for_each(|key| info!(key, "adopted from the WZML-X import")),
        Err(e) => warn!(error = %e, "WZML-X keys kept in `legacy` weren't adopted"),
    }
    Ok((store, Arc::new(config)))
}

fn parse(toml: &str) -> anyhow::Result<toml::Table> {
    toml.parse().map_err(|e: toml::de::Error| match e.span().and_then(|span| toml.get(..span.start)) {
        Some(before) => anyhow::anyhow!("{CONFIG}, line {}: {}", before.matches('\n').count() + 1, e.message()),
        None => anyhow::anyhow!("{CONFIG}: {}", e.message()),
    })
}

fn early(env: &HashMap<String, String>, file: &toml::Table, key: &str) -> Option<String> {
    let set = |value: &str| Some(value.trim().to_owned()).filter(|v| !v.is_empty());
    env.get(key).and_then(|v| set(v)).or_else(|| set(file.get(key)?.as_str()?))
}

fn database(token: Option<&str>) -> String {
    match token.and_then(|t| t.split_once(':')) {
        Some((id, _)) if !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()) => format!("rmlx_{id}"),
        _ => "rmlx".into(),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::{database, early, parse};

    #[test]
    fn each_bot_gets_its_own_database() {
        assert_eq!(database(Some("123456:secret")), "rmlx_123456");
        assert_eq!(database(None), "rmlx");
        assert_eq!(database(Some("not a token")), "rmlx");
    }

    #[test]
    fn a_config_parse_error_does_not_show_the_file() {
        let err = parse("OWNER_ID = 1\nBOT_TOKEN = 123456:secret\n").unwrap_err();
        let shown = format!("{err:?}");
        assert!(!shown.contains("secret"), "{shown}");
        assert!(shown.contains("line 2"), "{shown}");
    }

    #[test]
    fn an_empty_locked_key_is_unset() {
        let file = parse("DATABASE_URL = \"\"\nBOT_TOKEN = \" 1:a \"\n").unwrap();
        let env = HashMap::from([("DATABASE_URL".to_owned(), " ".to_owned())]);
        assert_eq!(early(&env, &file, "DATABASE_URL"), None);
        assert_eq!(early(&env, &file, "BOT_TOKEN").as_deref(), Some("1:a"));
        let env = HashMap::from([("DATABASE_URL".to_owned(), " mongodb://db ".to_owned())]);
        assert_eq!(early(&env, &file, "DATABASE_URL").as_deref(), Some("mongodb://db"));
    }
}
