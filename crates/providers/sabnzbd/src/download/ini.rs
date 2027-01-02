//! Writes SABnzbd's ini: base settings, allowed owner options, port, secret and usenet servers, with no browser, tray
//! icon, desktop notices or update check; each key once, and no value may start a new line or section. `config`,
//! `fixed`, `val`, `written`, `quote`; `servers`, `server`: parse and validate `USENET_SERVERS`.

use std::path::{Path, PathBuf};

use rmlx_types::py_literal::{PyValue, parse};
use rmlx_types::{Secret, TaskError};

const BASE: &[(&str, &str)] = &[
    ("bandwidth_perc", "100"),
    ("bandwidth_max", "125M"),
    ("cache_limit", "2G"),
    ("max_art_tries", "3"),
    ("top_only", "0"),
    ("sfv_check", "1"),
    ("enable_recursive", "1"),
    ("flat_unpack", "0"),
    ("pre_check", "1"),
    ("fail_hopeless_jobs", "1"),
    ("fast_fail", "1"),
    ("auto_disconnect", "1"),
    ("no_dupes", "3"),
    ("no_series_dupes", "0"),
    ("no_smart_dupes", "0"),
    ("dupes_propercheck", "1"),
    ("pause_on_pwrar", "1"),
    ("ignore_samples", "0"),
    ("deobfuscate_final_filenames", "1"),
    ("direct_unpack", "1"),
    ("propagation_delay", "0"),
    ("replace_spaces", "0"),
    ("replace_underscores", "0"),
    ("replace_dots", "0"),
    ("safe_postproc", "1"),
    ("enable_all_par", "0"),
    ("sanitize_safe", "0"),
    ("cleanup_list", ","),
    ("unwanted_extensions", ","),
    ("action_on_unwanted_extensions", "0"),
    ("unwanted_extensions_mode", "0"),
    ("new_nzb_on_failure", "0"),
    ("history_retention", "0"),
    ("quota_size", ""),
    ("quota_day", ""),
    ("quota_resume", "0"),
    ("quota_period", "m"),
    ("enable_par_cleanup", "1"),
    ("process_unpacked_par2", "1"),
    ("enable_multipar", "1"),
    ("enable_unrar", "1"),
    ("enable_7zip", "1"),
    ("enable_filejoin", "1"),
    ("enable_tsjoin", "1"),
    ("overwrite_files", "0"),
    ("ignore_unrar_dates", "0"),
    ("quick_check_ext_ignore", "nfo, sfv, srr"),
    ("req_completion_rate", "100.2"),
    ("size_limit", "0"),
    ("direct_unpack_threads", "3"),
    ("max_url_retries", "10"),
    ("downloader_sleep_time", "10"),
    ("receive_threads", "4"),
    ("direct_write", "1"),
    ("assembler_max_queue_size", "30"),
];

const FIELDS: &[&str] = &[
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

pub(crate) struct Dirs {
    pub(crate) incomplete: PathBuf,
    pub(crate) complete: PathBuf,
}

pub(crate) struct Server(Vec<(String, String)>);

impl Server {
    pub(crate) fn fields(&self) -> &[(String, String)] {
        &self.0
    }
}

pub(crate) fn config(port: u16, key: &Secret, dirs: &Dirs, servers: &[Server], options: &[(String, String)]) -> String {
    let mut lines: Vec<(String, Val)> = BASE.iter().map(|(k, v)| ((*k).to_owned(), val(v))).collect();
    for (name, value) in options {
        let value = val(value);
        if rmlx_types::options::sabnzbd::check(name).is_err() {
            tracing::warn!(option = name, "SABNZBD_OPTIONS: dropped");
            continue;
        }
        if written(&value).is_none() {
            tracing::warn!(option = name, "SABNZBD_OPTIONS: value can't be written");
            continue;
        }
        match lines.iter_mut().find(|(k, _)| k == name) {
            Some(line) => line.1 = value,
            None => lines.push((name.clone(), value)),
        }
    }
    lines.extend(fixed(port, key, dirs));
    let mut out = String::from("__version__ = 19\n__encoding__ = utf-8\n[misc]\n");
    for (name, value) in &lines {
        if let Some(text) = written(value) {
            out.push_str(&format!("{name} = {text}\n"));
        }
    }
    out.push_str("[acenter]\nacenter_enable = 0\n[ntfosd]\nntfosd_enable = 0\n");
    if !servers.is_empty() {
        out.push_str("[servers]\n");
        for server in servers {
            let name = server.0.iter().find(|(k, _)| k == "name").map_or(String::new(), |(_, v)| v.clone());
            out.push_str(&format!("[[{name}]]\n"));
            for (field, value) in &server.0 {
                if let Some(text) = written(&val(value)) {
                    out.push_str(&format!("{field} = {text}\n"));
                }
            }
        }
    }
    out
}

fn fixed(port: u16, key: &Secret, dirs: &Dirs) -> Vec<(String, Val)> {
    let key = key.expose();
    let dir = |path: &Path| Val::Text(path.to_string_lossy().into_owned());
    vec![
        ("host".into(), Val::Bare("127.0.0.1".into())),
        ("port".into(), Val::Bare(port.to_string())),
        ("api_key".into(), Val::Bare(key.to_owned())),
        ("nzb_key".into(), Val::Text(String::new())),
        ("username".into(), Val::Bare("admin".into())),
        ("password".into(), Val::Bare(key.to_owned())),
        ("inet_exposure".into(), Val::Bare("4".into())),
        ("url_base".into(), Val::Bare("/nzb".into())),
        ("download_dir".into(), dir(&dirs.incomplete)),
        ("complete_dir".into(), dir(&dirs.complete)),
        ("auto_browser".into(), Val::Bare("0".into())),
        ("check_new_rel".into(), Val::Bare("0".into())),
        ("tray_icon".into(), Val::Bare("0".into())),
        ("fixed_ports".into(), Val::Bare("1".into())),
        ("enable_https".into(), Val::Bare("0".into())),
        ("script_dir".into(), Val::Text(String::new())),
        ("pre_script".into(), Val::Bare("None".into())),
        ("end_queue_script".into(), Val::Bare("None".into())),
        ("queue_complete".into(), Val::Text(String::new())),
        ("permissions".into(), Val::Text(String::new())),
        ("host_whitelist".into(), Val::Bare(",".into())),
        ("local_ranges".into(), Val::Bare(",".into())),
        ("html_login".into(), Val::Bare("0".into())),
        ("config_lock".into(), Val::Bare("0".into())),
    ]
}

enum Val {
    Bare(String),
    Text(String),
}

fn val(text: &str) -> Val {
    if text.parse::<f64>().is_ok() || text == "," { Val::Bare(text.to_owned()) } else { Val::Text(text.to_owned()) }
}

fn written(value: &Val) -> Option<String> {
    match value {
        Val::Bare(text) if !text.contains(['\r', '\n', '\0']) => Some(text.clone()),
        Val::Text(text) => quote(text),
        _ => None,
    }
}

fn quote(text: &str) -> Option<String> {
    if text.contains(['\r', '\n', '\0']) || (text.contains('"') && text.contains('\'')) {
        return None;
    }
    Some(if text.contains('"') { format!("'{text}'") } else { format!("\"{text}\"") })
}

pub(crate) fn servers(text: &str) -> Result<Vec<Server>, TaskError> {
    let no_servers = || TaskError::failed("tg_nzb.no_servers", "no usable USENET_SERVERS");
    if text.trim().is_empty() {
        return Err(no_servers());
    }
    let list = match parse(text) {
        Ok(PyValue::List(items)) => items,
        Ok(_) => return Err(bad("not a list of servers")),
        Err(error) => return Err(bad(error)),
    };
    if list.is_empty() {
        return Err(no_servers());
    }
    let usable = ["host", "username", "password"]
        .iter()
        .all(|field| list[0].get(field).and_then(PyValue::as_str).is_some_and(|text| !text.is_empty()));
    if !usable {
        return Err(no_servers());
    }
    let servers: Vec<Server> = list.iter().map(server).collect::<Result<_, _>>()?;
    let names: Vec<&str> =
        servers.iter().filter_map(|s| s.0.iter().find(|(k, _)| k == "name")).map(|(_, v)| v.as_str()).collect();
    if names.iter().enumerate().any(|(i, name)| names[..i].contains(name)) {
        return Err(bad("two servers share a name"));
    }
    Ok(servers)
}

fn bad(error: impl std::fmt::Display) -> TaskError {
    let error = error.to_string();
    TaskError::with_args("tg_nzb.bad_server", &[("error", &error)], error.clone())
}

fn server(item: &PyValue) -> Result<Server, TaskError> {
    let name = item.get("name").and_then(PyValue::as_str).filter(|name| !name.is_empty());
    match name {
        Some(name) if name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | ' ')) => {}
        _ => return Err(bad("no name that can head a section")),
    }
    let mut fields = Vec::new();
    for field in FIELDS {
        let Some(value) = item.get(field) else { continue };
        let text = match value {
            PyValue::None => continue,
            PyValue::Bool(on) => u8::from(*on).to_string(),
            PyValue::Int(n) => n.to_string(),
            PyValue::Float(n) => n.to_string(),
            PyValue::Str(text) if quote(text).is_some() => text.clone(),
            PyValue::Str(_) => return Err(bad(format!("the {field} value can't be written"))),
            _ => return Err(bad(format!("the {field} value isn't a plain value"))),
        };
        fields.push(((*field).to_owned(), text));
    }
    Ok(Server(fields))
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use rmlx_types::options::sabnzbd::check;
    use rmlx_types::{Secret, TaskError};

    use super::{BASE, Dirs, config, servers};

    #[test]
    fn every_base_key_is_on_the_allowlist() {
        for (key, _) in BASE {
            assert!(check(key).is_ok(), "{key} is not allowed");
        }
    }

    #[test]
    fn the_ini_binds_localhost_holds_the_key_twice_and_the_servers() {
        let parsed = servers(
            r#"[
                {"name": "main", "host": "news.example.com", "port": 563, "timeout": 60, "username": "u",
                 "password": "p", "connections": 8, "ssl": True, "priority": 0},
                {"name": "backup", "host": "backup.example.com", "port": 119, "username": "u2", "password": "p2"}
            ]"#,
        )
        .unwrap();
        let options = [
            ("api_key".to_owned(), "evil".to_owned()),
            ("script_dir".to_owned(), "/bin/sh".to_owned()),
            ("bandwidth_max".to_owned(), "50M".to_owned()),
        ];
        let dirs = Dirs {
            incomplete: PathBuf::from("/data/sabnzbd/incomplete"),
            complete: PathBuf::from("/data/sabnzbd/complete"),
        };
        let text = config(8070, &Secret::new("k3y-abc123"), &dirs, &parsed, &options);

        assert!(text.contains("[[main]]\n") && text.contains("[[backup]]\n"));
        assert!(text.contains("name = \"main\"\n"));
        assert!(text.contains("host = \"news.example.com\"\n"));
        assert!(text.contains("port = 563\n") && text.contains("timeout = 60\n"));
        assert!(text.contains("connections = 8\n") && text.contains("ssl = 1\n"));
        assert!(text.contains("username = \"u2\"\n") && !text.contains("ssl_verify"));
        assert!(text.contains("api_key = k3y-abc123\n") && text.contains("password = k3y-abc123\n"));
        assert!(text.contains("host = 127.0.0.1\n") && text.contains("port = 8070\n"));
        assert!(!text.contains("0.0.0.0") && !text.contains("::"));
        assert!(!text.contains("evil") && !text.contains("/bin/sh"));
        assert_eq!(text.matches("bandwidth_max").count(), 1);
        assert!(text.contains("bandwidth_max = \"50M\"\n"));
        assert!(text.contains("download_dir = \"/data/sabnzbd/incomplete\"\n"));

        let refused = servers(r#"[{"name": "x", "host": "a\nb", "username": "u", "password": "p"}]"#);
        assert!(matches!(refused, Err(TaskError::Failed { key, .. }) if key == "tg_nzb.bad_server"));

        let none = servers(r#"[{"name": "x", "username": "u", "password": "p"}]"#);
        assert!(matches!(none, Err(TaskError::Failed { key, .. }) if key == "tg_nzb.no_servers"));
    }
}
