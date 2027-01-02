//! A plugin's own settings, typed and coerced as WZML-X does. `Setting`: `coerce` typed text, `fits`, `validate`;
//! secret values are write-only and shown masked.

use serde::{Deserialize, Serialize};

use super::{ManifestError, error};

/// One `[config_schema.<key>]` table: a setting that the owner can change.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Setting {
    /// Its type. `string` when not given.
    #[serde(rename = "type", default)]
    pub kind: Kind,
    /// Its value until the owner sets one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<Value>,
    /// The smallest number allowed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    /// The largest number allowed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
    /// The only values allowed, if any are listed. A `boolean` or `list` that the owner sets isn't checked.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<Value>,
    /// What the owner reads.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// Whether the value is shown only masked.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub secret: bool,
}

/// The type of a setting.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// `integer` or `int`.
    #[serde(alias = "int")]
    Integer,
    /// `float` or `number`.
    #[serde(alias = "number")]
    Float,
    /// `string`, the default.
    #[default]
    String,
    /// `boolean` or `bool`.
    #[serde(alias = "bool")]
    Boolean,
    /// `list`: several texts.
    List,
}

/// A setting's value.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Value {
    /// `true` or `false`.
    Boolean(bool),
    /// A whole number.
    Integer(i64),
    /// A number with a point.
    Float(f64),
    /// Text.
    Text(String),
    /// Several texts.
    List(Vec<String>),
}

impl Setting {
    /// Turns what the owner typed into a value: `yes`, `on` or `1` for a `boolean`, commas between the texts of a
    /// `list`.
    ///
    /// # Errors
    ///
    /// Text that says what is wrong with it: not of this type, out of bounds or not one of the choices.
    pub fn coerce(&self, raw: &str) -> Result<Value, String> {
        let text = raw.trim();
        let value = match self.kind {
            Kind::Boolean => {
                return match text.to_lowercase().as_str() {
                    "true" | "1" | "yes" | "on" => Ok(Value::Boolean(true)),
                    "false" | "0" | "no" | "off" => Ok(Value::Boolean(false)),
                    _ => Err("expected true or false".into()),
                };
            }
            Kind::List => {
                return Ok(Value::List(
                    text.split(',').map(str::trim).filter(|part| !part.is_empty()).map(String::from).collect(),
                ));
            }
            Kind::Integer => Value::Integer(text.parse().map_err(|_| "expected a whole number")?),
            Kind::Float => Value::Float(text.parse().map_err(|_| "expected a number")?),
            Kind::String => Value::Text(text.into()),
        };
        self.fits(&value)?;
        Ok(value)
    }

    fn fits(&self, value: &Value) -> Result<(), String> {
        #[expect(clippy::cast_precision_loss, reason = "a bound is compared as WZML-X does, in floating point")]
        let number = match value {
            Value::Integer(n) => Some(*n as f64),
            Value::Float(n) => Some(*n),
            _ => None,
        };
        if let Some(number) = number {
            if let Some(low) = self.min.filter(|low| number < *low) {
                return Err(format!("must be at least {low}"));
            }
            if let Some(high) = self.max.filter(|high| number > *high) {
                return Err(format!("must be at most {high}"));
            }
        }
        if !self.choices.is_empty() && !self.choices.contains(value) {
            let choices: Vec<String> = self.choices.iter().map(Value::to_string).collect();
            return Err(format!("must be one of {}", choices.join(", ")));
        }
        Ok(())
    }

    pub(super) fn validate(&self, field: &str) -> Result<(), ManifestError> {
        let Some(default) = &self.default else { return Ok(()) };
        let matches = matches!(
            (self.kind, default),
            (Kind::Integer, Value::Integer(_))
                | (Kind::Float, Value::Float(_) | Value::Integer(_))
                | (Kind::String, Value::Text(_))
                | (Kind::Boolean, Value::Boolean(_))
                | (Kind::List, Value::List(_))
        );
        if !matches {
            return Err(error(format!("{field}.default"), "doesn't match the setting's type"));
        }
        self.fits(default).map_err(|why| error(format!("{field}.default"), why))
    }
}

impl std::fmt::Display for Value {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Boolean(b) => write!(f, "{b}"),
            Self::Integer(n) => write!(f, "{n}"),
            Self::Float(n) => write!(f, "{n}"),
            Self::Text(text) => f.write_str(text),
            Self::List(items) => f.write_str(&items.join(", ")),
        }
    }
}
