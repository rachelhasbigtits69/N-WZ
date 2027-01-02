//! Writes `USENET_SERVERS` back as Python literal text. `repr`: writes the whole list; `quoted`: an escaped
//! single-quoted string; `item`: writes one value.

use rmlx_types::py_literal::PyValue;

pub(super) fn repr(servers: &[Vec<(String, PyValue)>]) -> String {
    let mut out = String::from("[");
    for (at, server) in servers.iter().enumerate() {
        if at > 0 {
            out.push_str(", ");
        }
        out.push('{');
        for (at, (key, value)) in server.iter().enumerate() {
            if at > 0 {
                out.push_str(", ");
            }
            out.push_str(&format!("{}: {}", quoted(key), item(value)));
        }
        out.push('}');
    }
    out.push(']');
    out
}

fn quoted(text: &str) -> String {
    format!("'{}'", text.replace('\\', "\\\\").replace('\'', "\\'"))
}

fn item(value: &PyValue) -> String {
    match value {
        PyValue::None => "None".into(),
        PyValue::Bool(true) => "True".into(),
        PyValue::Bool(false) => "False".into(),
        PyValue::Int(n) => n.to_string(),
        PyValue::Float(n) => format!("{n:?}"),
        PyValue::Str(text) => quoted(text),
        PyValue::List(items) => format!("[{}]", items.iter().map(item).collect::<Vec<_>>().join(", ")),
        PyValue::Dict(pairs) => {
            format!(
                "{{{}}}",
                pairs.iter().map(|(k, v)| format!("{}: {}", item(k), item(v))).collect::<Vec<_>>().join(", ")
            )
        }
    }
}
