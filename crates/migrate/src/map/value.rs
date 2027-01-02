//! Reads WZML-X values as RMLX settings, the way WZML-X reads them. `convert`: one value, empty meaning unset, `Misfit`
//! when it doesn't fit; `load_dict`, `to_kind`, `list`: conversions; `proxies`, `proxy`: Pyrogram's proxy dicts, one
//! per line, as links; `python_str`, `python_literal`, `toml`: output forms; `shown`: report text with secrets masked.

use bson::Bson;
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use rmlx_engine::core::portal::from_wzmlx;
use rmlx_types::py_literal::{self, PyValue};
use rmlx_types::{Kind, OptionValue, Secret, SettingSpec};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Misfit;

pub(crate) fn convert(spec: &SettingSpec, value: &Bson) -> Result<Option<OptionValue>, Misfit> {
    let value = match spec.key.as_str() {
        "TG_PROXY" | "HELPER_BOT_PROXIES" | "HELPER_USER_PROXIES" => proxies(value)?,
        key => load_dict(key, value),
    };
    let text_form = matches!(spec.key.as_str(), "DRIVE_CAT" | "EXCLUDED_EXTENSIONS") || spec.key.ends_with("METADATA");
    let converted = match &value {
        Bson::Document(_) | Bson::Array(_) if text_form => from_wzmlx(spec, &value.clone().into_relaxed_extjson()),
        _ => to_kind(&spec.kind, &value)?,
    };
    match &converted {
        Some(value) if spec.validate(value).is_err() => Err(Misfit),
        _ => Ok(converted),
    }
}

fn load_dict(key: &str, value: &Bson) -> Bson {
    match (key, value) {
        ("DEFAULT_UPLOAD", Bson::String(upload)) if upload != "gd" => Bson::String("rc".into()),
        ("BASE_URL" | "RCLONE_SERVE_URL" | "INDEX_URL" | "SEARCH_API_LINK", Bson::String(url)) => {
            Bson::String(url.trim_matches('/').into())
        }
        ("USENET_SERVERS", Bson::Array(servers))
            if !servers
                .first()
                .and_then(Bson::as_document)
                .is_some_and(|s| s.get_str("host").is_ok_and(|h| !h.is_empty())) =>
        {
            Bson::Array(Vec::new())
        }
        _ => value.clone(),
    }
}

fn proxies(value: &Bson) -> Result<Bson, Misfit> {
    let text = match value {
        Bson::Document(dict) if !dict.is_empty() => python_literal(value).ok_or(Misfit)?,
        Bson::String(text) if !text.trim().is_empty() => text.clone(),
        other => return Ok(other.clone()),
    };
    let lines = text.lines().map(|line| match (line.trim(), py_literal::parse(line.trim())) {
        ("", _) => Ok("none".to_owned()),
        (_, Ok(dict @ PyValue::Dict(_))) => proxy(&dict).ok_or(Misfit),
        (line, _) => Ok(line.to_owned()),
    });
    Ok(Bson::String(lines.collect::<Result<Vec<_>, _>>()?.join("\n")))
}

fn proxy(dict: &PyValue) -> Option<String> {
    let text = |key: &str| dict.get(key).and_then(PyValue::as_str).map(str::trim).filter(|text| !text.is_empty());
    let (scheme, host) = (text("scheme")?.to_lowercase(), text("hostname")?);
    let port: u16 = match dict.get("port")? {
        PyValue::Int(port) => (*port).try_into().ok()?,
        port => port.as_str()?.trim().parse().ok()?,
    };
    let host = if host.contains(':') { format!("[{host}]") } else { host.to_owned() };
    let quoted = |text: &str| utf8_percent_encode(text, NON_ALPHANUMERIC).to_string();
    let user = text("username").map(|name| match text("password") {
        Some(password) => format!("{}:{}@", quoted(name), quoted(password)),
        None => format!("{}@", quoted(name)),
    });
    Some(format!("{scheme}://{}{host}:{port}", user.unwrap_or_default()))
}

fn to_kind(kind: &Kind, value: &Bson) -> Result<Option<OptionValue>, Misfit> {
    use OptionValue as V;
    let int = |value: &Bson| match value {
        Bson::Int32(n) => Some(i64::from(*n)),
        Bson::Int64(n) => Some(*n),
        _ => None,
    };
    Ok(Some(match (kind, value) {
        (_, Bson::Null) => return Ok(None),
        (_, Bson::String(text)) if text.trim().is_empty() => return Ok(None),
        (_, Bson::Array(items)) if items.is_empty() => return Ok(None),
        (_, Bson::Document(doc)) if doc.is_empty() => return Ok(None),
        (Kind::Bool, Bson::Boolean(b)) => V::Bool(*b),
        (Kind::Bool, other) => {
            V::Bool(matches!(python_str(other).ok_or(Misfit)?.to_lowercase().as_str(), "true" | "1" | "yes"))
        }
        (Kind::Int { .. }, Bson::Boolean(b)) => V::Int(i64::from(*b)),
        #[expect(clippy::cast_possible_truncation, reason = "Python's int() of a float")]
        (Kind::Int { .. }, Bson::Double(f)) if f.is_finite() => V::Int(f.trunc() as i64),
        (Kind::Int { .. }, Bson::String(text)) => V::Int(text.trim().parse().map_err(|_| Misfit)?),
        (Kind::Int { .. }, other) => V::Int(int(other).ok_or(Misfit)?),
        (Kind::Float { .. }, Bson::Int32(n)) => V::Float(f64::from(*n)),
        #[expect(clippy::cast_precision_loss, reason = "Python's float() of an int")]
        (Kind::Float { .. }, Bson::Int64(n)) => V::Float(*n as f64),
        (Kind::Float { .. }, Bson::Double(f)) => V::Float(*f),
        (Kind::Float { .. }, Bson::String(text)) => V::Float(text.trim().parse().map_err(|_| Misfit)?),
        (Kind::Str { .. } | Kind::Any | Kind::Python(_), Bson::String(text)) => V::Str(text.trim().into()),
        (Kind::Str { .. } | Kind::Any | Kind::Python(_), Bson::Boolean(_)) => return Err(Misfit),
        (Kind::Str { .. } | Kind::Any | Kind::Python(_), other) => V::Str(python_literal(other).ok_or(Misfit)?),
        (Kind::List(inner), Bson::Array(items)) => V::List(list(inner, items.iter())?),
        (Kind::List(inner), Bson::String(text)) => {
            let items = text.split(|c: char| c.is_whitespace() || c == ',').filter(|item| !item.is_empty());
            V::List(list(inner, items.map(|item| Bson::String(item.into())).collect::<Vec<_>>().iter())?)
        }
        (Kind::List(inner), other) => V::List(list(inner, [other])?),
        (Kind::Pairs, Bson::Document(doc)) => V::List(
            doc.iter()
                .map(|(key, value)| Some(V::Str(format!("{key}={}", python_str(value)?))))
                .collect::<Option<_>>()
                .ok_or(Misfit)?,
        ),
        (Kind::Pairs, Bson::String(text)) => V::List(text.split_whitespace().map(|p| V::Str(p.into())).collect()),
        (Kind::Pairs, Bson::Array(items)) => V::List(
            items.iter().map(|item| item.as_str().map(|s| V::Str(s.into()))).collect::<Option<_>>().ok_or(Misfit)?,
        ),
        _ => return Err(Misfit),
    }))
}

fn list<'a>(inner: &Kind, items: impl IntoIterator<Item = &'a Bson>) -> Result<Vec<OptionValue>, Misfit> {
    items.into_iter().filter_map(|item| to_kind(inner, item).transpose()).collect()
}

fn python_str(value: &Bson) -> Option<String> {
    Some(match value {
        Bson::String(text) => text.clone(),
        Bson::Boolean(b) => if *b { "true" } else { "false" }.into(),
        Bson::Int32(n) => n.to_string(),
        Bson::Int64(n) => n.to_string(),
        Bson::Double(f) => format!("{f:?}"),
        _ => return None,
    })
}

fn python_literal(value: &Bson) -> Option<String> {
    Some(match value {
        Bson::Null => "None".into(),
        Bson::Boolean(b) => if *b { "True" } else { "False" }.into(),
        Bson::String(text) => serde_json::to_string(text).ok()?,
        Bson::Array(items) => format!("[{}]", items.iter().map(python_literal).collect::<Option<Vec<_>>>()?.join(", ")),
        Bson::Document(doc) => {
            let pairs =
                doc.iter().map(|(k, v)| Some(format!("{}: {}", serde_json::to_string(k).ok()?, python_literal(v)?)));
            format!("{{{}}}", pairs.collect::<Option<Vec<_>>>()?.join(", "))
        }
        other => python_str(other)?,
    })
}

pub(crate) fn toml(value: &OptionValue) -> toml::Value {
    match value {
        OptionValue::Bool(b) => toml::Value::Boolean(*b),
        OptionValue::Int(n) => toml::Value::Integer(*n),
        OptionValue::Float(f) => toml::Value::Float(*f),
        OptionValue::Str(text) => toml::Value::String(text.clone()),
        OptionValue::List(items) => toml::Value::Array(items.iter().map(toml).collect()),
    }
}

pub(crate) fn shown(spec: &SettingSpec, value: &OptionValue) -> String {
    match value {
        OptionValue::Str(text) if spec.secret => Secret::new(text.as_str()).masked(),
        _ if spec.secret => "***".into(),
        OptionValue::Str(text) => text.clone(),
        OptionValue::List(items) => items.iter().map(|item| shown(spec, item)).collect::<Vec<_>>().join(" "),
        OptionValue::Bool(b) => b.to_string(),
        OptionValue::Int(n) => n.to_string(),
        OptionValue::Float(f) => f.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use bson::{Bson, doc};
    use rmlx_types::{OptionValue, settings};

    use super::convert;

    fn spec(key: &str) -> rmlx_types::SettingSpec {
        settings().into_iter().find(|s| s.key == key).unwrap()
    }

    #[test]
    fn values_are_read_as_wzmlx_reads_them() {
        let list = |items: &[&str]| OptionValue::List(items.iter().map(|&i| OptionValue::Str(i.into())).collect());
        let sudo = convert(&spec("SUDO_USERS"), &Bson::String("1 2".into()));
        assert_eq!(sudo, Ok(Some(OptionValue::List(vec![OptionValue::Int(1), OptionValue::Int(2)]))));
        assert_eq!(convert(&spec("ARCHIVE_LIMIT"), &Bson::Int32(50)), Ok(Some(OptionValue::Float(50.0))));
        assert_eq!(convert(&spec("CMD_SUFFIX"), &Bson::String(" ".into())), Ok(None));
        let options = convert(&spec("YT_DLP_OPTIONS"), &Bson::Document(doc! { "format": "best", "n": 2 }));
        assert_eq!(options, Ok(Some(OptionValue::Str(r#"{"format": "best", "n": 2}"#.into()))));
        let aria2 = convert(&spec("ARIA2C_OPTIONS"), &Bson::Document(doc! { "split": "10", "pause": true }));
        assert_eq!(aria2, Ok(Some(list(&["split=10", "pause=true"]))));
        let proxy = |key: &str, value: Bson| convert(&spec(key), &value);
        let url = |url: &str| Ok(Some(OptionValue::Str(url.into())));
        let dict = doc! { "scheme": "socks5", "hostname": "h.x", "port": 1234, "username": "me", "password": "p@:1" };
        assert_eq!(proxy("TG_PROXY", Bson::Document(dict)), url("socks5://me:p%40%3A1@h.x:1234"));
        let text = "{'scheme': 'HTTP', 'hostname': '::1', 'port': '80'}";
        assert_eq!(proxy("TG_PROXY", Bson::String(text.into())), url("http://[::1]:80"));
        assert_eq!(proxy("TG_PROXY", Bson::String("socks5://h:1".into())), url("socks5://h:1"));
        assert!(proxy("TG_PROXY", Bson::Document(doc! { "scheme": "socks5" })).is_err(), "no host");
        let lines = format!("{text}\n\nsocks5://h:1");
        assert_eq!(proxy("HELPER_BOT_PROXIES", Bson::String(lines)), url("http://[::1]:80\nnone\nsocks5://h:1"));
        assert!(convert(&spec("STATUS_UPDATE_INTERVAL"), &Bson::Int32(2)).is_err(), "below the minimum");
    }
}
