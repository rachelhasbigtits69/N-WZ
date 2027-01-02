//! Approving, enabling, disabling and plugin settings, applied at restart. `approve`, `enable`, `disable`: record
//! state; `settings`: schema values, secrets masked and write-only; `set_setting`: coerces the owner's text or resets
//! to default.

use rmlx_plugin_api::manifest::{SettingKind, Value};
use rmlx_types::{OptionValue, PluginSetting, Secret};

use super::{Error, Lifecycle, approves, read_manifest};

impl Lifecycle {
    pub async fn approve(&self, name: &str) -> Result<(), Error> {
        let mut record = self.record(name).await?;
        let manifest = read_manifest(&self.folder(name))?;
        record.permissions = manifest.permissions.iter().map(ToString::to_string).collect();
        Ok(self.store.save(&record).await?)
    }

    pub async fn enable(&self, name: &str) -> Result<(), Error> {
        let mut record = self.record(name).await?;
        if !approves(&record, &read_manifest(&self.folder(name))?) {
            return Err(Error::Refused(format!("{name} needs the owner to approve its permissions first")));
        }
        record.enabled = true;
        Ok(self.store.save(&record).await?)
    }

    pub async fn disable(&self, name: &str) -> Result<(), Error> {
        let mut record = self.record(name).await?;
        record.enabled = false;
        Ok(self.store.save(&record).await?)
    }

    pub async fn settings(&self, name: &str) -> Result<Vec<PluginSetting>, Error> {
        let record = self.record(name).await?;
        let manifest = read_manifest(&self.folder(name))?;
        let settings = manifest.config_schema.iter().map(|(key, setting)| {
            let value = record.settings.get(key).map(text);
            PluginSetting {
                key: key.clone(),
                kind: kind(setting.kind).into(),
                description: setting.description.clone(),
                value: if setting.secret { value.map(|value| Secret::new(value).masked()) } else { value },
                default: setting.default.as_ref().map(ToString::to_string),
                secret: setting.secret,
                min: setting.min.map(|n| n.to_string()),
                max: setting.max.map(|n| n.to_string()),
                choices: setting.choices.iter().map(ToString::to_string).collect(),
            }
        });
        Ok(settings.collect())
    }

    pub async fn set_setting(&self, name: &str, key: &str, value: Option<&str>) -> Result<(), Error> {
        let mut record = self.record(name).await?;
        let manifest = read_manifest(&self.folder(name))?;
        let missing = || Error::Refused(format!("{key} is not a setting of {name}"));
        let setting = manifest.config_schema.get(key).ok_or_else(missing)?;
        match value {
            Some(raw) => {
                let value = setting.coerce(raw).map_err(Error::Refused)?;
                record.settings.insert(key.into(), option(value));
            }
            None => {
                record.settings.remove(key);
            }
        }
        Ok(self.store.save(&record).await?)
    }
}

fn kind(kind: SettingKind) -> &'static str {
    match kind {
        SettingKind::Integer => "int",
        SettingKind::Float => "float",
        SettingKind::String => "str",
        SettingKind::Boolean => "bool",
        SettingKind::List => "list",
    }
}

fn option(value: Value) -> OptionValue {
    match value {
        Value::Boolean(b) => OptionValue::Bool(b),
        Value::Integer(n) => OptionValue::Int(n),
        Value::Float(n) => OptionValue::Float(n),
        Value::Text(text) => OptionValue::Str(text),
        Value::List(items) => OptionValue::List(items.into_iter().map(OptionValue::Str).collect()),
    }
}

fn text(value: &OptionValue) -> String {
    match value {
        OptionValue::Bool(b) => b.to_string(),
        OptionValue::Int(n) => n.to_string(),
        OptionValue::Float(n) => n.to_string(),
        OptionValue::Str(text) => text.clone(),
        OptionValue::List(items) => items.iter().map(text).collect::<Vec<_>>().join(", "),
    }
}
