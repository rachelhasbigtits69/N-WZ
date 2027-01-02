//! Every operation and setting described once as data. `Schema`: `validate` refuses unknown keys; `OpSpec`: role and
//! effect required; `SettingSpec`: scope, sensitivity, `validate`, `editor`; `Role`, `Kind`. Secrets are write-only
//! and shown masked.

pub(crate) mod catalog;
mod json;
pub mod pages;

pub use catalog::*;
pub use json::json;

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::task::options::OptionValue;
use crate::task::py_literal::{self, PyValue};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Role {
    User,
    Sudo,
    Owner,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Effect {
    Read,
    Write,
    Destructive,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PyShape {
    Dict,
    DictOfLists,
    Servers,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Kind {
    Bool,
    Int { min: Option<i64>, max: Option<i64> },
    Float { min: Option<f64>, max: Option<f64> },
    Str { choices: Vec<String> },
    List(Box<Kind>),
    Pairs,
    Python(PyShape),
    Any,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Field {
    pub name: String,
    pub kind: Kind,
    pub required: bool,
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum SchemaError {
    #[error("unknown option `{0}`")]
    Unknown(String),
    #[error("missing option `{0}`")]
    Missing(String),
    #[error("option `{0}` has the wrong type")]
    WrongType(String),
    #[error("option `{0}` is out of range")]
    OutOfRange(String),
    #[error("option `{0}` isn't one of the allowed values")]
    NotAChoice(String),
    #[error("option `{0}` has no JSON schema")]
    NoJson(String),
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Schema {
    pub fields: Vec<Field>,
}

impl Schema {
    pub fn validate(&self, values: &BTreeMap<String, OptionValue>) -> Result<(), SchemaError> {
        if let Some(key) = values.keys().find(|key| !self.fields.iter().any(|f| &f.name == *key)) {
            return Err(SchemaError::Unknown(key.clone()));
        }
        for field in &self.fields {
            match values.get(&field.name) {
                Some(value) => check(&field.name, &field.kind, value)?,
                None if field.required => return Err(SchemaError::Missing(field.name.clone())),
                None => {}
            }
        }
        Ok(())
    }
}

fn check(name: &str, kind: &Kind, value: &OptionValue) -> Result<(), SchemaError> {
    let err = |make: fn(String) -> SchemaError| Err(make(name.to_owned()));
    match (kind, value) {
        (Kind::Any, _) | (Kind::Bool, OptionValue::Bool(_)) => Ok(()),
        (Kind::Int { min, max }, OptionValue::Int(v)) => {
            if min.is_some_and(|m| *v < m) || max.is_some_and(|m| *v > m) {
                return err(SchemaError::OutOfRange);
            }
            Ok(())
        }
        (Kind::Float { min, max }, OptionValue::Float(v)) => {
            if !v.is_finite() || min.is_some_and(|m| *v < m) || max.is_some_and(|m| *v > m) {
                return err(SchemaError::OutOfRange);
            }
            Ok(())
        }
        (Kind::Str { choices }, OptionValue::Str(v)) => {
            if !choices.is_empty() && !choices.contains(v) {
                return err(SchemaError::NotAChoice);
            }
            Ok(())
        }
        (Kind::List(inner), OptionValue::List(items)) => items.iter().try_for_each(|item| check(name, inner, item)),
        (Kind::Python(PyShape::Servers), OptionValue::Str(text)) => {
            let Ok(PyValue::List(items)) = py_literal::parse(text) else { return err(SchemaError::WrongType) };
            let server = |item: &PyValue| {
                let PyValue::Dict(pairs) = item else { return false };
                pairs.iter().all(|(k, _)| k.as_str().is_some())
                    && item.get("host").is_some_and(|h| h.as_str().is_some_and(|s| !s.is_empty()))
            };
            if items.iter().all(server) { Ok(()) } else { err(SchemaError::WrongType) }
        }
        (Kind::Python(shape), OptionValue::Str(text)) => {
            let Ok(PyValue::Dict(pairs)) = py_literal::parse(text) else { return err(SchemaError::WrongType) };
            let fits = |(k, v): &(PyValue, PyValue)| {
                k.as_str().is_some() && (*shape == PyShape::Dict || matches!(v, PyValue::List(_)))
            };
            if pairs.iter().all(fits) { Ok(()) } else { err(SchemaError::WrongType) }
        }
        (Kind::Pairs, OptionValue::List(items)) => {
            let pair = |item: &OptionValue| matches!(item, OptionValue::Str(s) if s.split_once('=').is_some_and(|(k, _)| !k.trim().is_empty()));
            if items.iter().all(pair) { Ok(()) } else { err(SchemaError::WrongType) }
        }
        _ => err(SchemaError::WrongType),
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OpSpec {
    pub name: String,
    pub description: String,
    pub input: Schema,
    pub role: Role,
    pub effect: Effect,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Scope {
    Bot,
    User,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Sensitivity {
    Locked,
    Owner,
    Sudo,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SettingSpec {
    pub key: String,
    pub kind: Kind,
    pub default: Option<OptionValue>,
    pub scope: Scope,
    pub sensitivity: Sensitivity,
    pub secret: bool,
    pub description: String,
}

impl SettingSpec {
    #[must_use]
    pub fn runtime_editable(&self) -> bool {
        self.sensitivity != Sensitivity::Locked
    }

    pub fn validate(&self, value: &OptionValue) -> Result<(), SchemaError> {
        check(&self.key, &self.kind, value)
    }

    #[must_use]
    pub const fn editor(&self) -> Option<Role> {
        match self.sensitivity {
            Sensitivity::Locked => None,
            Sensitivity::Owner => Some(Role::Owner),
            Sensitivity::Sudo => Some(Role::Sudo),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use proptest::prelude::*;

    use super::{Field, Kind, Schema, SchemaError, Scope, Sensitivity, SettingSpec};
    use crate::task::options::OptionValue;

    fn schema() -> Schema {
        let field =
            |name: &str, kind, required| Field { name: name.into(), kind, required, description: String::new() };
        Schema {
            fields: vec![
                field("count", Kind::Int { min: Some(1), max: Some(10) }, true),
                field("mode", Kind::Str { choices: vec!["a".into(), "b".into()] }, false),
                field("tags", Kind::List(Box::new(Kind::Str { choices: vec![] })), false),
            ],
        }
    }

    fn values(pairs: &[(&str, OptionValue)]) -> BTreeMap<String, OptionValue> {
        pairs.iter().map(|(k, v)| ((*k).into(), v.clone())).collect()
    }

    proptest! {
        #[test]
        fn ints_are_accepted_only_inside_their_limits(n in any::<i64>()) {
            let result = schema().validate(&values(&[("count", OptionValue::Int(n))]));
            let expected = if (1..=10).contains(&n) { Ok(()) } else { Err(SchemaError::OutOfRange("count".into())) };
            prop_assert_eq!(result, expected);
        }

        #[test]
        fn unknown_keys_are_refused(key in "[a-z]{1,12}") {
            prop_assume!(!["count", "mode", "tags"].contains(&key.as_str()));
            let result = schema().validate(&values(&[("count", OptionValue::Int(1)), (&key, OptionValue::Bool(true))]));
            prop_assert_eq!(result, Err(SchemaError::Unknown(key)));
        }
    }

    #[test]
    fn missing_wrong_type_and_bad_choice_are_refused() {
        let s = schema();
        let one = ("count", OptionValue::Int(1));
        assert_eq!(s.validate(&values(&[])), Err(SchemaError::Missing("count".into())));
        assert_eq!(
            s.validate(&values(&[("count", OptionValue::Str("1".into()))])),
            Err(SchemaError::WrongType("count".into()))
        );
        assert_eq!(
            s.validate(&values(&[one.clone(), ("mode", OptionValue::Str("c".into()))])),
            Err(SchemaError::NotAChoice("mode".into()))
        );
        assert_eq!(
            s.validate(&values(&[one, ("tags", OptionValue::List(vec![OptionValue::Int(2)]))])),
            Err(SchemaError::WrongType("tags".into()))
        );
    }

    #[test]
    fn locked_settings_are_never_runtime_editable() {
        let setting = |sensitivity| SettingSpec {
            key: "K".into(),
            kind: Kind::Bool,
            default: None,
            scope: Scope::Bot,
            sensitivity,
            secret: false,
            description: String::new(),
        };
        assert!(!setting(Sensitivity::Locked).runtime_editable());
        assert_eq!(setting(Sensitivity::Locked).editor(), None);
        assert!(setting(Sensitivity::Owner).runtime_editable());
        assert!(setting(Sensitivity::Sudo).runtime_editable());
    }
}
