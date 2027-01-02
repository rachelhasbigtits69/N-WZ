//! Bot settings with precedence defaults, `config.toml`, environment, database. `Config::load`, `replace_file`, `set`:
//! load and change, writes holding a lock from store to memory; `user`: one user's view; `shown`, `list`: secrets
//! masked on every read path; `overridable`: locked keys never come from the database.

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;

use arc_swap::ArcSwap;
use rmlx_store::{Setting, Store, StoreError, User};
use rmlx_types::{Kind, OptionValue, SchemaError, Scope, Secret, Sensitivity, SettingSpec, Settings, UserId};
use thiserror::Error;
use tokio::sync::watch;

mod hashed;
pub(crate) mod reference;

pub use hashed::password_matches;
pub use reference::reference;

use hashed::hashed;

type Values = HashMap<String, OptionValue>;

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("config.toml: {0}")]
    Toml(String),
    #[error("`{0}` can't be read as its type")]
    Parse(String),
    #[error(transparent)]
    Invalid(#[from] SchemaError),
    #[error("unknown setting `{0}`")]
    Unknown(String),
    #[error("`{0}` is locked: set it in config.toml or the environment")]
    Locked(String),
    #[error(transparent)]
    Store(#[from] StoreError),
}

pub struct Config {
    specs: HashMap<String, SettingSpec>,
    base: ArcSwap<Values>,
    bot: ArcSwap<Values>,
    env: HashMap<String, String>,
    file: Option<PathBuf>,
    store: Arc<dyn Store>,
    writes: tokio::sync::Mutex<()>,
    changed: watch::Sender<()>,
}

impl fmt::Debug for Config {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Config").field("settings", &self.specs.len()).finish_non_exhaustive()
    }
}

impl Config {
    pub async fn load(
        store: Arc<dyn Store>,
        specs: Vec<SettingSpec>,
        toml: &str,
        env: &HashMap<String, String>,
    ) -> Result<Self, ConfigError> {
        let specs: HashMap<_, _> = specs.into_iter().map(|s| (s.key.clone(), s)).collect();
        let base = base(&specs, toml, env)?;
        let bot = overlay(&specs, base.clone(), &*store).await?;
        Ok(Self {
            specs,
            base: ArcSwap::from_pointee(base),
            bot: ArcSwap::from_pointee(bot),
            env: env.clone(),
            file: None,
            store,
            writes: tokio::sync::Mutex::default(),
            changed: watch::channel(()).0,
        })
    }

    #[must_use]
    pub fn with_file(mut self, path: impl Into<PathBuf>) -> Self {
        self.file = Some(path.into());
        self
    }

    pub async fn replace_file(&self, toml: &str) -> Result<(), ConfigError> {
        let Some(path) = &self.file else { return Err(ConfigError::Toml("no config file to write".into())) };
        let mut base = base(&self.specs, toml, &self.env)?;
        let old = self.base.load();
        for spec in self.specs.values().filter(|s| s.sensitivity == Sensitivity::Locked) {
            match old.get(&spec.key) {
                Some(value) => base.insert(spec.key.clone(), value.clone()),
                None => base.remove(&spec.key),
            };
        }
        let _writing = self.writes.lock().await;
        let failed = |e: std::io::Error| ConfigError::Toml(e.to_string());
        tokio::fs::write(path, toml).await.map_err(failed)?;
        #[cfg(unix)]
        tokio::fs::set_permissions(path, std::os::unix::fs::PermissionsExt::from_mode(0o600)).await.map_err(failed)?;
        let bot = overlay(&self.specs, base.clone(), &*self.store).await?;
        self.base.store(Arc::new(base));
        self.bot.store(Arc::new(bot));
        self.changed.send_replace(());
        Ok(())
    }

    pub async fn set(&self, key: &str, value: Option<OptionValue>) -> Result<(), ConfigError> {
        let spec = self.spec(key)?;
        if spec.sensitivity == Sensitivity::Locked {
            return Err(ConfigError::Locked(key.into()));
        }
        let _writing = self.writes.lock().await;
        let value = value.map(|value| hashed(key, value)).transpose()?;
        match &value {
            Some(value) => {
                spec.validate(value)?;
                self.store.save(&Setting { key: key.into(), value: value.clone() }).await?;
            }
            None => self.store.remove::<Setting>(key).await?,
        }
        self.bot.rcu(|bot| {
            let mut bot = Values::clone(bot);
            match value.clone().or_else(|| self.base.load().get(key).cloned()) {
                Some(value) => bot.insert(key.into(), value),
                None => bot.remove(key),
            };
            bot
        });
        self.changed.send_replace(());
        Ok(())
    }

    pub fn touch(&self) {
        self.changed.send_replace(());
    }

    #[must_use]
    pub fn changes(&self) -> watch::Receiver<()> {
        self.changed.subscribe()
    }

    pub async fn user(&self, user: UserId) -> Result<UserSettings, ConfigError> {
        let own = self.store.load::<User>(user.0).await?.map(|u| u.settings).unwrap_or_default();
        let own = own
            .into_iter()
            .filter(|(key, value)| {
                self.specs.get(key).is_some_and(|spec| spec.scope == Scope::User && overridable(spec, value))
            })
            .collect();
        Ok(UserSettings { own, bot: self.bot.load_full() })
    }

    #[must_use]
    pub fn shown(&self, settings: &dyn Settings, key: &str) -> Option<OptionValue> {
        let spec = self.specs.get(key)?;
        let value = settings.get(key)?;
        Some(match value {
            _ if hashed::HASHED.contains(&key) => OptionValue::Str("***".into()),
            OptionValue::Str(text) if spec.secret => OptionValue::Str(Secret::new(text).masked()),
            _ if spec.secret => OptionValue::Str("***".into()),
            value => value,
        })
    }

    #[must_use]
    pub fn list(&self, settings: &dyn Settings) -> Vec<(String, OptionValue)> {
        let mut keys: Vec<_> = self.specs.keys().collect();
        keys.sort();
        keys.into_iter().filter_map(|key| Some((key.clone(), self.shown(settings, key)?))).collect()
    }

    fn spec(&self, key: &str) -> Result<&SettingSpec, ConfigError> {
        self.specs.get(key).ok_or_else(|| ConfigError::Unknown(key.into()))
    }
}

impl Settings for Config {
    fn get(&self, key: &str) -> Option<OptionValue> {
        self.bot.load().get(key).cloned()
    }
}

pub struct UserSettings {
    own: BTreeMap<String, OptionValue>,
    bot: Arc<Values>,
}

impl fmt::Debug for UserSettings {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UserSettings").finish_non_exhaustive()
    }
}

const OWN_ONLY: &[&str] = &["USER_SESSION"];

impl UserSettings {
    #[must_use]
    pub fn own(&self, key: &str) -> bool {
        self.own.contains_key(key)
    }
}

impl Settings for UserSettings {
    fn get(&self, key: &str) -> Option<OptionValue> {
        let bot = || self.bot.get(key).filter(|_| !OWN_ONLY.contains(&key));
        self.own.get(key).or_else(bot).cloned()
    }

    fn own_value(&self, key: &str) -> Option<OptionValue> {
        self.own.get(key).cloned()
    }
}

fn base(
    specs: &HashMap<String, SettingSpec>,
    toml: &str,
    env: &HashMap<String, String>,
) -> Result<Values, ConfigError> {
    let file: toml::Table = toml.parse().map_err(|e: toml::de::Error| ConfigError::Toml(e.message().into()))?;
    let mut base = Values::new();
    for spec in specs.values() {
        let value = match (env.get(&spec.key), file.get(&spec.key)) {
            (Some(text), _) if !text.trim().is_empty() => Some(parse(&spec.kind, text, &spec.key)?),
            (_, Some(value)) => from_toml(&spec.kind, value, &spec.key)?,
            _ => None,
        };
        if let Some(value) = value.or_else(|| spec.default.clone()).map(|value| hashed(&spec.key, value)).transpose()? {
            spec.validate(&value)?;
            base.insert(spec.key.clone(), value);
        }
    }
    Ok(base)
}

async fn overlay(
    specs: &HashMap<String, SettingSpec>,
    mut bot: Values,
    store: &dyn Store,
) -> Result<Values, ConfigError> {
    for Setting { key, value } in store.load_all::<Setting>().await? {
        if specs.get(&key).is_some_and(|spec| overridable(spec, &value))
            && let Ok(value) = hashed(&key, value)
        {
            bot.insert(key, value);
        }
    }
    Ok(bot)
}

fn overridable(spec: &SettingSpec, value: &OptionValue) -> bool {
    spec.sensitivity != Sensitivity::Locked && spec.validate(value).is_ok()
}

pub(crate) fn parse(kind: &Kind, text: &str, key: &str) -> Result<OptionValue, ConfigError> {
    let bad = || ConfigError::Parse(key.into());
    let text = text.trim();
    Ok(match kind {
        Kind::Bool => OptionValue::Bool(text.to_lowercase().parse().map_err(|_| bad())?),
        Kind::Int { .. } => OptionValue::Int(text.parse().map_err(|_| bad())?),
        Kind::Float { .. } => OptionValue::Float(text.parse().map_err(|_| bad())?),
        Kind::Str { .. } | Kind::Any | Kind::Python(_) => OptionValue::Str(text.into()),
        Kind::List(inner) => {
            OptionValue::List(text.split_whitespace().map(|item| parse(inner, item, key)).collect::<Result<_, _>>()?)
        }
        Kind::Pairs => OptionValue::List(text.split_whitespace().map(|p| OptionValue::Str(p.into())).collect()),
    })
}

fn from_toml(kind: &Kind, value: &toml::Value, key: &str) -> Result<Option<OptionValue>, ConfigError> {
    use toml::Value as V;
    Ok(Some(match (kind, value) {
        (_, V::String(text)) if text.trim().is_empty() => return Ok(None),
        (Kind::Str { .. } | Kind::Any | Kind::Python(_), V::String(text)) => OptionValue::Str(text.clone()),
        (_, V::String(text)) => parse(kind, text, key)?,
        (_, V::Boolean(b)) => OptionValue::Bool(*b),
        (Kind::Float { .. }, V::Integer(n)) => OptionValue::Float(*n as f64),
        (_, V::Integer(n)) => OptionValue::Int(*n),
        (_, V::Float(n)) => OptionValue::Float(*n),
        (Kind::Pairs, V::Table(pairs)) => OptionValue::List(
            pairs
                .iter()
                .map(|(k, v)| v.as_str().map(|v| OptionValue::Str(format!("{k}={v}"))))
                .collect::<Option<_>>()
                .ok_or_else(|| ConfigError::Parse(key.into()))?,
        ),
        (Kind::Pairs, V::Array(items)) => OptionValue::List(
            items
                .iter()
                .map(|i| i.as_str().map(|s| OptionValue::Str(s.into())))
                .collect::<Option<_>>()
                .ok_or_else(|| ConfigError::Parse(key.into()))?,
        ),
        (Kind::List(inner), V::Array(items)) => OptionValue::List(
            items.iter().filter_map(|item| from_toml(inner, item, key).transpose()).collect::<Result<_, _>>()?,
        ),
        _ => return Err(ConfigError::Parse(key.into())),
    }))
}

#[cfg(test)]
mod tests;
