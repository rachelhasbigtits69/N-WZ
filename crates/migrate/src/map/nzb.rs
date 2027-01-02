//! Reads WZML-X's `SABnzbd.ini` into `USENET_SERVERS` and `SABNZBD_OPTIONS`. `import`: does it; `Ini`, `parse`,
//! `unquote`: the parser; `server`, `quoted`: one server as a Python dict literal. The ini holds logins and keys, so
//! it is never stored or shown.

use bson::Document;
use rmlx_types::OptionValue;
use rmlx_types::options::sabnzbd::check;

use super::Ctx;
use super::files::bytes;
use crate::MigrateError;

const KEYS: &[&str] = &[
    "name",
    "displayname",
    "host",
    "port",
    "timeout",
    "username",
    "password",
    "connections",
    "ssl",
    "ssl_verify",
    "ssl_ciphers",
    "enable",
    "required",
    "optional",
    "retention",
    "send_group",
    "priority",
];
const INTS: &[&str] = &[
    "port",
    "timeout",
    "connections",
    "ssl",
    "ssl_verify",
    "enable",
    "required",
    "optional",
    "retention",
    "send_group",
    "priority",
];

pub(crate) async fn import(ctx: &mut Ctx, doc: Option<Document>) -> Result<(), MigrateError> {
    let ini = doc
        .filter(|doc| !doc.is_empty())
        .and_then(|doc| doc.into_iter().find(|(key, _)| key == "SABnzbd__ini" || key == "SABnzbd.ini"))
        .and_then(|(_, value)| bytes(&value))
        .filter(|ini| !ini.is_empty());
    let Some(ini) = ini else { return Ok(()) };
    let parsed = parse(&String::from_utf8_lossy(&ini));

    let mut servers = Vec::new();
    for (name, pairs) in &parsed.servers {
        match server(name, pairs) {
            Some(text) => servers.push(text),
            None => ctx.report.dropped(&format!("SABnzbd.ini [servers] {name}"), "server has no host"),
        }
    }
    if !servers.is_empty() {
        ctx.report.converted(format!("SABnzbd.ini → USENET_SERVERS ({} servers)", servers.len()));
        let text = OptionValue::Str(format!("[{}]", servers.join(", ")));
        ctx.config.set("USENET_SERVERS", Some(text)).await?;
        ctx.report.count("settings");
    }

    let mut options = Vec::new();
    let mut dropped = Vec::new();
    for (key, value) in &parsed.misc {
        if check(key).is_ok() {
            options.push(OptionValue::Str(format!("{key}={value}")));
        } else {
            dropped.push(key.as_str());
        }
    }
    if !options.is_empty() {
        ctx.report.converted(format!("SABnzbd.ini → SABNZBD_OPTIONS ({} options)", options.len()));
        ctx.config.set("SABNZBD_OPTIONS", Some(OptionValue::List(options))).await?;
        ctx.report.count("settings");
    }
    if !dropped.is_empty() {
        ctx.report.note(format!("SABnzbd.ini [misc]: dropped {}", dropped.join(", ")));
    }
    if !parsed.other.is_empty() {
        let names = parsed.other.iter().map(|name| format!("[{name}]")).collect::<Vec<_>>();
        ctx.report.note(format!("SABnzbd.ini: sections {} are not imported", names.join(", ")));
    }
    Ok(())
}

struct Ini {
    misc: Vec<(String, String)>,
    servers: Vec<(String, Vec<(String, String)>)>,
    other: Vec<String>,
}

fn parse(text: &str) -> Ini {
    let mut ini = Ini { misc: Vec::new(), servers: Vec::new(), other: Vec::new() };
    let mut misc = false;
    let mut servers = false;
    let mut server = None;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if let Some(name) = line.strip_prefix("[[").and_then(|rest| rest.strip_suffix("]]")) {
            server = None;
            if servers {
                ini.servers.push((name.trim().into(), Vec::new()));
                server = Some(ini.servers.len() - 1);
            }
            continue;
        }
        if let Some(name) = line.strip_prefix('[').and_then(|rest| rest.strip_suffix(']')) {
            let name = name.trim();
            misc = name == "misc";
            servers = name == "servers";
            server = None;
            if !misc && !servers && !ini.other.iter().any(|section| section == name) {
                ini.other.push(name.into());
            }
            continue;
        }
        let Some((key, value)) = line.split_once('=') else { continue };
        let key = key.trim();
        if key.is_empty() {
            continue;
        }
        let pair = (key.to_owned(), unquote(value.trim()).to_owned());
        if misc {
            ini.misc.push(pair);
        } else if let Some(server) = server {
            ini.servers[server].1.push(pair);
        }
    }
    ini
}

fn unquote(value: &str) -> &str {
    for quote in ['\'', '"'] {
        if value.len() > 1 && value.starts_with(quote) && value.ends_with(quote) {
            return &value[1..value.len() - 1];
        }
    }
    value
}

fn server(name: &str, pairs: &[(String, String)]) -> Option<String> {
    let value = |key: &str| pairs.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str());
    if value("host").is_none_or(str::is_empty) {
        return None;
    }
    let mut dict = format!("{{'name': {}", quoted(name));
    for key in &KEYS[1..] {
        let Some(value) = value(key) else { continue };
        let item = if INTS.contains(key) {
            value.parse::<i64>().map_or_else(|_| quoted(value), |n| n.to_string())
        } else {
            quoted(value)
        };
        dict.push_str(&format!(", {}: {item}", quoted(key)));
    }
    Some(format!("{dict}}}"))
}

fn quoted(text: &str) -> String {
    format!("'{}'", text.replace('\\', "\\\\").replace('\'', "\\'"))
}
