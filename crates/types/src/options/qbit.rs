//! `check`: refuses qBittorrent preferences that run programs, move files outside the task or open the web UI.

const REFUSED: &[&str] =
    &["save_path", "temp_path", "temp_path_enabled", "export_dir", "export_dir_fin", "scan_dirs", "use_https"];

pub fn check(name: &str) -> Result<(), String> {
    let name = name.trim();
    let prefixed = ["autorun_", "web_ui_", "bypass_", "mail_notification_", "ssl_", "file_log_", "alternative_webui_"]
        .iter()
        .any(|p| name.starts_with(p));
    if prefixed || REFUSED.contains(&name) { Err(name.to_owned()) } else { Ok(()) }
}
