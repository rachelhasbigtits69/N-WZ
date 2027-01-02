//! `json`: an operation's schema as strict tool-use JSON Schema; `kind_json`: one field; `bounds`: writes limits as
//! text, since strict mode refuses them.

use serde_json::{Map, Value, json};

use super::{Kind, Schema, SchemaError};

pub fn json(schema: &Schema) -> Result<Value, SchemaError> {
    let mut properties = Map::new();
    for field in &schema.fields {
        properties.insert(field.name.clone(), kind_json(&field.name, &field.kind)?);
    }
    let required: Vec<&str> = schema.fields.iter().filter(|f| f.required).map(|f| f.name.as_str()).collect();
    Ok(json!({
        "type": "object",
        "properties": properties,
        "required": required,
        "additionalProperties": false,
    }))
}

fn kind_json(name: &str, kind: &Kind) -> Result<Value, SchemaError> {
    let mut object = Map::new();
    match kind {
        Kind::Bool => {
            object.insert("type".into(), json!("boolean"));
        }
        Kind::Int { min, max } => {
            object.insert("type".into(), json!("integer"));
            if let Some(text) = bounds(*min, *max) {
                object.insert("description".into(), json!(text));
            }
        }
        Kind::Float { min, max } => {
            object.insert("type".into(), json!("number"));
            if let Some(text) = bounds(*min, *max) {
                object.insert("description".into(), json!(text));
            }
        }
        Kind::Str { choices } => {
            object.insert("type".into(), json!("string"));
            if !choices.is_empty() {
                object.insert("enum".into(), json!(choices));
            }
        }
        Kind::List(inner) => {
            object.insert("type".into(), json!("array"));
            object.insert("items".into(), kind_json(name, inner)?);
        }
        Kind::Any | Kind::Pairs | Kind::Python(_) => return Err(SchemaError::NoJson(name.to_owned())),
    }
    Ok(Value::Object(object))
}

fn bounds(min: Option<impl std::fmt::Display>, max: Option<impl std::fmt::Display>) -> Option<String> {
    match (min, max) {
        (Some(min), Some(max)) => Some(format!("from {min} to {max}")),
        (Some(min), None) => Some(format!("at least {min}")),
        (None, Some(max)) => Some(format!("at most {max}")),
        (None, None) => None,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::{Field, Kind, Schema, SchemaError, json};

    fn field(name: &str, kind: Kind, required: bool) -> Field {
        Field { name: name.into(), kind, required, description: String::new() }
    }

    #[test]
    fn a_schema_becomes_strict_json_schema() {
        let schema = Schema {
            fields: vec![
                field("count", Kind::Int { min: Some(1), max: Some(10) }, true),
                field("mode", Kind::Str { choices: vec!["a".into(), "b".into()] }, false),
                field("tags", Kind::List(Box::new(Kind::Str { choices: vec![] })), false),
            ],
        };
        assert_eq!(
            json(&schema),
            Ok(json!({
                "type": "object",
                "properties": {
                    "count": {"type": "integer", "description": "from 1 to 10"},
                    "mode": {"type": "string", "enum": ["a", "b"]},
                    "tags": {"type": "array", "items": {"type": "string"}}
                },
                "required": ["count"],
                "additionalProperties": false
            }))
        );
    }

    #[test]
    fn a_kind_without_a_json_form_is_refused() {
        let schema = Schema { fields: vec![field("value", Kind::Any, false)] };
        assert_eq!(json(&schema), Err(SchemaError::NoJson("value".into())));
    }
}
