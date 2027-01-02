//! Structured answers and the one JSON Schema check of model output, shared with tool inputs. `settle`: parses a
//! finished turn's text and sums usage; `check`: validates the strict subset of JSON Schema.

use serde_json::Value;

use crate::llm::{LlmError, Stop, TurnEvent, Usage};

pub(crate) fn settle(events: Vec<TurnEvent>, schema: &Value) -> Result<(Value, Usage), LlmError> {
    if !events.contains(&TurnEvent::Stop(Stop::End)) {
        return Err(LlmError::BadAnswer);
    }
    let mut usage = Usage { input: 0, output: 0, cache_read: 0, cache_write: 0 };
    let mut text = String::new();
    for event in events {
        match event {
            TurnEvent::Text(piece) => text.push_str(&piece),
            TurnEvent::Usage(more) => {
                usage.input = usage.input.saturating_add(more.input);
                usage.output = usage.output.saturating_add(more.output);
                usage.cache_read = usage.cache_read.saturating_add(more.cache_read);
                usage.cache_write = usage.cache_write.saturating_add(more.cache_write);
            }
            _ => {}
        }
    }
    let answer = serde_json::from_str::<Value>(&text).map_err(|_| LlmError::BadAnswer)?;
    check(&answer, schema).map_err(|_| LlmError::BadAnswer)?;
    Ok((answer, usage))
}

pub(crate) fn check(value: &Value, schema: &Value) -> Result<(), String> {
    at(value, schema, "$")
}

fn at(value: &Value, schema: &Value, path: &str) -> Result<(), String> {
    let Some(schema) = schema.as_object() else { return Err(path.to_owned()) };
    for (keyword, rule) in schema {
        let fits = match keyword.as_str() {
            "type" => {
                let named = |kind: &Value| kind.as_str().is_some_and(|kind| is(value, kind));
                named(rule) || rule.as_array().is_some_and(|kinds| kinds.iter().any(named))
            }
            "enum" => rule.as_array().is_some_and(|options| options.contains(value)),
            "const" => rule == value,
            "anyOf" => rule.as_array().is_some_and(|options| options.iter().any(|s| at(value, s, path).is_ok())),
            "required" => value.as_object().is_none_or(|object| {
                rule.as_array()
                    .is_some_and(|keys| keys.iter().all(|k| k.as_str().is_some_and(|k| object.contains_key(k))))
            }),
            "additionalProperties" => {
                let known = schema.get("properties").and_then(Value::as_object);
                *rule == Value::Bool(false)
                    && value
                        .as_object()
                        .is_none_or(|object| object.keys().all(|k| known.is_some_and(|p| p.contains_key(k))))
            }
            "properties" => {
                if let (Some(object), Some(fields)) = (value.as_object(), rule.as_object()) {
                    for (key, field) in object {
                        if let Some(field_schema) = fields.get(key) {
                            at(field, field_schema, &format!("{path}.{key}"))?;
                        }
                    }
                }
                rule.is_object()
            }
            "items" => {
                for (i, item) in value.as_array().into_iter().flatten().enumerate() {
                    at(item, rule, &format!("{path}[{i}]"))?;
                }
                true
            }
            "description" | "title" | "default" | "format" | "examples" => true,
            _ => false,
        };
        if !fits {
            return Err(path.to_owned());
        }
    }
    Ok(())
}

fn is(value: &Value, kind: &str) -> bool {
    match kind {
        "object" => value.is_object(),
        "array" => value.is_array(),
        "string" => value.is_string(),
        "integer" => value.is_i64() || value.is_u64(),
        "number" => value.is_number(),
        "boolean" => value.is_boolean(),
        "null" => value.is_null(),
        _ => false,
    }
}
