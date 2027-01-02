//! Settings export and import, sealed under a passphrase in a file WZML-X also opens. `export_settings`: the caller's
//! own values; `import_settings`: sets only what the caller could set in the menu; `to_wzmlx`, `from_wzmlx`,
//! `wzmlx_name`: value shape and name conversion.

use rmlx_types::py_literal::{self, PyValue};
use rmlx_types::{Actor, ChatRef, Kind, OptionValue, SettingSpec, Settings, settings};
use serde_json::{Map, Value, json};
use zeroize::Zeroizing;

use super::{Core, CoreError};
use crate::access::gates::Refusal;
use crate::config::settings::ConfigError;
use crate::crypto::sealed::{self, EXPORT_AAD, Record, SealError};

const VERSION: u64 = 1;
const KIND: &str = "wzmlx-user-settings";
const MAX_BYTES: usize = 512 * 1024;
const BLOCKED: &[&str] = &[
    "THUMBNAIL",
    "RCLONE_CONFIG",
    "TOKEN_PICKLE",
    "USER_COOKIE_FILE",
    "AUTH",
    "SUDO",
    "BLACKLIST",
    "is_auth",
    "is_sudo",
    "VERIFY_TOKEN",
    "VERIFY_TIME",
    "token",
    "time",
    "thread_ids",
    "_id",
    "USER_SESSION",
];
const ALWAYS_EXCLUDED: [&str; 2] = ["aria2", "!qB"];

fn refused(key: &'static str) -> CoreError {
    CoreError::Refused(Refusal::new(key, &[]))
}

fn seal_error(error: SealError) -> CoreError {
    refused(match error {
        SealError::Empty => "portal.empty_passphrase",
        SealError::BadPassphrase | SealError::Params => "portal.bad_passphrase",
        SealError::Failed => "portal.failed",
    })
}

impl Core {
    pub async fn export_settings(
        &self,
        actor: &Actor,
        chat: Option<ChatRef>,
        passphrase: &str,
    ) -> Result<(Vec<u8>, usize), CoreError> {
        let keys = self.user_settings(actor, chat).await?;
        let user = self.config.user(actor.user).await?;
        let specs = settings();
        let mut body = Map::new();
        for key in keys.iter().filter(|k| k.own && !BLOCKED.contains(&k.key.as_str())) {
            let spec = specs.iter().find(|s| s.key == key.key);
            if let Some(value) = spec.zip(user.get(&key.key)).and_then(|(spec, value)| to_wzmlx(spec, value)) {
                body.insert(wzmlx_name(&key.key).into(), value);
            }
        }
        if body.is_empty() {
            return Err(refused("portal.nothing"));
        }
        let count = body.len();
        let plain = Zeroizing::new(Value::Object(body).to_string());
        let (record, _key) = sealed::seal(passphrase, EXPORT_AAD, &plain).await.map_err(seal_error)?;
        let mut file = json!(record);
        file["kind"] = KIND.into();
        file["count"] = count.into();
        Ok((serde_json::to_vec_pretty(&file).map_err(|_| refused("portal.failed"))?, count))
    }

    pub async fn import_settings(
        &self,
        actor: &Actor,
        chat: Option<ChatRef>,
        file: &[u8],
        passphrase: &str,
    ) -> Result<(usize, Vec<String>), CoreError> {
        self.check(actor, &self.ops.set_user_setting, None, chat).await?;
        if file.len() > MAX_BYTES {
            return Err(refused("portal.too_big"));
        }
        let envelope: Value = serde_json::from_slice(file).map_err(|_| refused("portal.not_export"))?;
        if envelope.get("kind").and_then(Value::as_str) != Some(KIND) {
            return Err(refused("portal.not_export"));
        }
        if envelope.get("v").and_then(Value::as_u64).unwrap_or(0) > VERSION {
            return Err(refused("portal.newer"));
        }
        let record: Record = serde_json::from_value(envelope).map_err(|_| refused("portal.not_export"))?;
        let (plain, _key) = sealed::open(passphrase, EXPORT_AAD, &record).await.map_err(seal_error)?;
        let Ok(Value::Object(body)) = serde_json::from_str(plain.expose()) else {
            return Err(refused("portal.unreadable"));
        };
        let specs = settings();
        let (mut taken, mut ignored) = (0, Vec::new());
        for (name, value) in body {
            let key = rmlx_name(&name);
            let spec = specs.iter().find(|s| s.key == key && !BLOCKED.contains(&key));
            let Some(value) = spec.and_then(|spec| from_wzmlx(spec, &value)) else {
                ignored.push(name);
                continue;
            };
            match self.set_user_setting(actor, chat, key, Some(value)).await {
                Ok(()) => taken += 1,
                Err(e @ CoreError::Config(ConfigError::Store(_))) => return Err(e),
                Err(_) => ignored.push(name),
            }
        }
        if taken == 0 {
            return Err(refused("portal.nothing_restored"));
        }
        ignored.sort();
        Ok((taken, ignored))
    }
}

fn wzmlx_name(key: &str) -> &str {
    if key == "DRIVE_CAT_MODE" { "drive_cat_mode" } else { key }
}

fn rmlx_name(name: &str) -> &str {
    if name == "drive_cat_mode" { "DRIVE_CAT_MODE" } else { name }
}

fn to_wzmlx(spec: &SettingSpec, value: OptionValue) -> Option<Value> {
    let OptionValue::Str(text) = value else { return serde_json::to_value(value).ok() };
    Some(match spec.key.as_str() {
        _ if text.is_empty() => return None,
        "DRIVE_CAT" => Value::Object(
            text.lines()
                .filter_map(|line| {
                    let mut parts = line.split('|').map(str::trim);
                    let (name, id) = (parts.next()?, parts.next()?);
                    Some((name.into(), json!({ "drive_id": id, "index_link": parts.next().unwrap_or_default() })))
                })
                .collect(),
        ),
        "EXCLUDED_EXTENSIONS" => ALWAYS_EXCLUDED.into_iter().chain(text.split_whitespace()).collect(),
        key if key.ends_with("METADATA") => Value::Object(metadata(&text)),
        _ if matches!(spec.kind, Kind::Python(_)) => py_literal::parse(&text).map_or(Value::String(text), |v| json(&v)),
        _ => Value::String(text),
    })
}

pub fn from_wzmlx(spec: &SettingSpec, value: &Value) -> Option<OptionValue> {
    let joined = |items: Vec<String>, sep: &str| (!items.is_empty()).then(|| OptionValue::Str(items.join(sep)));
    match (spec.key.as_str(), value) {
        ("DRIVE_CAT", Value::Object(cats)) => {
            let field = |cat: &Value, name| cat.get(name).and_then(Value::as_str).unwrap_or_default().to_owned();
            let lines =
                cats.iter().map(|(name, c)| format!("{name}|{}|{}", field(c, "drive_id"), field(c, "index_link")));
            joined(lines.collect(), "\n")
        }
        ("EXCLUDED_EXTENSIONS", Value::Array(items)) => {
            let kept = items.iter().filter_map(Value::as_str).filter(|x| !ALWAYS_EXCLUDED.contains(x));
            joined(kept.map(Into::into).collect(), " ")
        }
        (key, Value::Object(pairs)) if key.ends_with("METADATA") => {
            let text = |v: &Value| v.as_str().map_or_else(|| v.to_string(), str::to_owned).replace('|', "\\|");
            joined(pairs.iter().map(|(k, v)| format!("{k}={}", text(v))).collect(), "|")
        }
        (_, Value::Object(_)) if matches!(spec.kind, Kind::Python(_)) => Some(OptionValue::Str(python(value))),
        _ => scalar(&spec.kind, value),
    }
}

fn scalar(kind: &Kind, value: &Value) -> Option<OptionValue> {
    Some(match (kind, value) {
        (Kind::Bool, Value::Bool(b)) => OptionValue::Bool(*b),
        (Kind::Int { .. }, Value::Number(n)) => OptionValue::Int(n.as_i64()?),
        (Kind::Float { .. }, Value::Number(n)) => OptionValue::Float(n.as_f64()?),
        (Kind::List(inner), Value::Array(items)) => {
            OptionValue::List(items.iter().map(|item| scalar(inner, item)).collect::<Option<_>>()?)
        }
        (_, Value::Number(n)) => OptionValue::Str(n.to_string()),
        (_, Value::String(text)) if !text.is_empty() => OptionValue::Str(text.clone()),
        _ => return None,
    })
}

fn metadata(text: &str) -> Map<String, Value> {
    let (mut pairs, mut part, mut chars) = (Map::new(), String::new(), text.chars().peekable());
    loop {
        match chars.next() {
            Some('\\') if chars.peek() == Some(&'|') => {
                chars.next();
                part.push('|');
            }
            c @ (Some('|') | None) => {
                if let Some((k, v)) = part.split_once('=') {
                    pairs.insert(k.trim().into(), v.trim().into());
                }
                part.clear();
                if c.is_none() {
                    return pairs;
                }
            }
            Some(c) => part.push(c),
        }
    }
}

fn json(value: &PyValue) -> Value {
    match value {
        PyValue::None => Value::Null,
        PyValue::Bool(b) => Value::Bool(*b),
        PyValue::Int(n) => Value::from(*n),
        PyValue::Float(f) => Value::from(*f),
        PyValue::Str(s) => Value::from(s.as_str()),
        PyValue::List(items) => items.iter().map(json).collect(),
        PyValue::Dict(pairs) => Value::Object(
            pairs
                .iter()
                .map(|(k, v)| (k.as_str().map_or_else(|| json(k).to_string(), str::to_owned), json(v)))
                .collect(),
        ),
    }
}

fn python(value: &Value) -> String {
    let list = |items: Vec<String>| items.join(", ");
    match value {
        Value::Null => "None".into(),
        Value::Bool(b) => if *b { "True" } else { "False" }.into(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => quoted(s),
        Value::Array(items) => format!("[{}]", list(items.iter().map(python).collect())),
        Value::Object(pairs) => {
            format!("{{{}}}", list(pairs.iter().map(|(k, v)| format!("{}: {}", quoted(k), python(v))).collect()))
        }
    }
}

fn quoted(s: &str) -> String {
    let mut out = String::from("'");
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\'' => out.push_str("\\'"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            c => out.push(c),
        }
    }
    out.push('\'');
    out
}

#[cfg(test)]
mod tests {
    use rmlx_store::User;
    use rmlx_types::OptionValue;
    use rmlx_types::py_literal::{self, PyValue};

    use crate::core::settings::UserValue;
    use crate::core::tests::{OWNER, SUDO, USER, actor, setup};

    const PASSPHRASE: &str = "correct horse battery";

    const WZMLX: &str = include_str!("portal/wzmlx-settings.json");

    fn own(values: &[UserValue], key: &str) -> Option<OptionValue> {
        values.iter().find(|v| v.key == key && v.own).and_then(|v| v.value.clone())
    }

    fn text(values: &[UserValue], key: &str) -> String {
        match own(values, key) {
            Some(OptionValue::Str(text)) => text,
            other => panic!("{key}: {other:?}"),
        }
    }

    #[tokio::test]
    async fn a_wzmlx_export_imports_without_its_privileges_or_session() {
        let s = setup().await;
        let me = actor(USER);
        let (taken, ignored) = s.core.import_settings(&me, None, WZMLX.as_bytes(), PASSPHRASE).await.unwrap();
        assert_eq!((taken, &ignored[..]), (9, &["SUDO".to_owned(), "USER_SESSION".to_owned()][..]));
        let values = s.core.user_settings(&me, None).await.unwrap();
        assert_eq!(text(&values, "DRIVE_CAT"), "Movies|0AbCdEf|https://idx.example/0:");
        let metadata = serde_json::json!({ "title": "A|B", "artist": "C" });
        assert_eq!(Some(super::metadata(&text(&values, "METADATA"))), metadata.as_object().cloned());
        assert_eq!(text(&values, "EXCLUDED_EXTENSIONS"), "nfo txt");
        assert_eq!(own(&values, "DRIVE_CAT_MODE"), Some(OptionValue::Bool(true)));
        assert_eq!(own(&values, "LEECH_SPLIT_SIZE"), Some(OptionValue::Int(2_097_152_000)));
        let options = py_literal::parse(&text(&values, "YT_DLP_OPTIONS")).unwrap();
        assert_eq!(options.get("writesubtitles"), Some(&PyValue::Bool(true)));
        let user = s.store.load::<User>(USER.0).await.unwrap().unwrap();
        assert!(!user.sudo && user.session.is_none() && !user.settings.contains_key("USER_SESSION"), "{user:?}");
    }

    #[tokio::test]
    async fn an_import_sets_only_what_the_importer_could_set_in_the_menu() {
        let s = setup().await;
        let owner = actor(OWNER);
        let set = |key, value| s.core.set_user_setting(&owner, None, key, Some(value));
        set("LEECH_PREFIX", OptionValue::Str("@me".into())).await.unwrap();
        set("YT_DLP_OPTIONS", OptionValue::Str("{'proxy': 'socks5://h'}".into())).await.unwrap();
        let (file, _) = s.core.export_settings(&owner, None, PASSPHRASE).await.unwrap();
        let (taken, ignored) = s.core.import_settings(&actor(USER), None, &file, PASSPHRASE).await.unwrap();
        assert_eq!((taken, &ignored[..]), (1, &["YT_DLP_OPTIONS".to_owned()][..]), "a User may not set proxy");
    }

    #[tokio::test]
    async fn an_export_opens_on_import_into_another_user() {
        let s = setup().await;
        let (from, to) = (actor(OWNER), actor(SUDO));
        let set = |key, value| s.core.set_user_setting(&from, None, key, Some(value));
        set("LEECH_PREFIX", OptionValue::Str("@me".into())).await.unwrap();
        set("FFMPEG_CMDS", OptionValue::Str("{'sub': ['-i in.mkv -c copy out.mp4']}".into())).await.unwrap();
        set("METADATA", OptionValue::Str(r"title=A\|B|artist=C".into())).await.unwrap();
        let (file, count) = s.core.export_settings(&from, None, PASSPHRASE).await.unwrap();
        assert_eq!(count, 3);
        let wrong = s.core.import_settings(&to, None, &file, "another").await.unwrap_err();
        assert_eq!(wrong.key(), "portal.bad_passphrase");
        assert_eq!(s.core.import_settings(&to, None, &file, PASSPHRASE).await.unwrap(), (3, Vec::new()));
        let (a, b) = (s.core.user_settings(&from, None).await.unwrap(), s.core.user_settings(&to, None).await.unwrap());
        assert_eq!(own(&b, "LEECH_PREFIX"), own(&a, "LEECH_PREFIX"));
        assert_eq!(super::metadata(&text(&b, "METADATA")), super::metadata(&text(&a, "METADATA")));
        let parsed = |v: &[UserValue]| py_literal::parse(&text(v, "FFMPEG_CMDS")).unwrap();
        assert_eq!(parsed(&b), parsed(&a));
    }
}
