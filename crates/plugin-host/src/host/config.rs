//! The `config` import: the plugin's own settings, owner-set or schema default, never a bot setting or a key outside
//! its schema. `get`: reads one; `owned`, `text`, `default`: value conversions.

use rmlx_plugin_api::host::config::{self, Value};
use rmlx_plugin_api::manifest;
use rmlx_store::Plugin as Record;
use rmlx_types::OptionValue;

use super::{State, failed};

impl config::Host for State {
    async fn get(&mut self, key: String) -> wasmtime::Result<Option<Value>> {
        let plugin = &self.plugin;
        let Some(setting) = plugin.manifest.config_schema.get(&key) else { return Ok(None) };
        let record = plugin.store.load::<Record>(&plugin.manifest.name).await;
        let record = record.map_err(|e| wasmtime::Error::new(failed(format!("the plugin's settings: {e}"))))?;
        let set = record.and_then(|mut record| record.settings.remove(&key));
        Ok(set.map(owned).or_else(|| setting.default.clone().map(default)))
    }
}

fn owned(value: OptionValue) -> Value {
    match value {
        OptionValue::Bool(b) => Value::Boolean(b),
        OptionValue::Int(n) => Value::Integer(n),
        OptionValue::Float(n) => Value::Float(n),
        OptionValue::Str(text) => Value::Text(text),
        OptionValue::List(items) => Value::List(items.into_iter().map(text).collect()),
    }
}

fn text(value: OptionValue) -> String {
    match value {
        OptionValue::Bool(b) => b.to_string(),
        OptionValue::Int(n) => n.to_string(),
        OptionValue::Float(n) => n.to_string(),
        OptionValue::Str(text) => text,
        OptionValue::List(items) => items.into_iter().map(text).collect::<Vec<_>>().join(","),
    }
}

fn default(value: manifest::Value) -> Value {
    match value {
        manifest::Value::Boolean(b) => Value::Boolean(b),
        manifest::Value::Integer(n) => Value::Integer(n),
        manifest::Value::Float(n) => Value::Float(n),
        manifest::Value::Text(text) => Value::Text(text),
        manifest::Value::List(items) => Value::List(items),
    }
}
