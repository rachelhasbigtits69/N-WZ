//! JDownloader's config files, written into its `cfg/`. `write`: writes them all, mode 0600 since they can hold the
//! my.jdownloader password; `remote_api`: the localhost-only local API; `ffmpeg`: ffmpeg's path; `my_jdownloader`:
//! autoconnect only when both credentials are set; `foreign_addresses`: finds non-loopback addresses.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::Path;

use serde_json::{Value, json};

const REMOTE: &str = "org.jdownloader.api.RemoteAPIConfig.json";
const FFMPEG: &str = "org.jdownloader.controlling.ffmpeg.FFmpegSetup.json";
const MY_JD: &str = "org.jdownloader.api.myjdownloader.MyJDownloaderSettings.json";

pub(super) fn remote_api(port: u16) -> Value {
    json!({
        "localapiserverheaderaccesscontrollalloworigin": "",
        "deprecatedapiport": port,
        "localapiserverheaderxcontenttypeoptions": "nosniff",
        "localapiserverheaderxframeoptions": "DENY",
        "externinterfaceenabled": false,
        "deprecatedapilocalhostonly": true,
        "localapiserverheaderreferrerpolicy": "no-referrer",
        "deprecatedapienabled": true,
        "localapiserverheadercontentsecuritypolicy": "default-src 'self'",
        "jdanywhereapienabled": false,
        "externinterfacelocalhostonly": true,
        "localapiserverheaderxxssprotection": "1; mode=block",
    })
}

pub(super) fn ffmpeg(path: &Path) -> Value {
    json!({ "binarypath": path.to_string_lossy() })
}

pub(super) fn my_jdownloader(email: &str, pass: &str, device: &str) -> Value {
    if email.is_empty() || pass.is_empty() {
        json!({ "autoconnectenabledv2": false, "devicename": device })
    } else {
        json!({ "autoconnectenabledv2": true, "devicename": device, "email": email, "password": pass })
    }
}

pub(super) fn write(cfg_dir: &Path, port: u16, ffmpeg: Option<&Path>, my: Option<(&str, &str)>) -> io::Result<()> {
    fs::create_dir_all(cfg_dir)?;
    write_file(&cfg_dir.join(REMOTE), &remote_api(port).to_string())?;
    if let Some(path) = ffmpeg {
        write_file(&cfg_dir.join(FFMPEG), &self::ffmpeg(path).to_string())?;
    }
    let (email, pass) = my.unwrap_or(("", ""));
    write_file(&cfg_dir.join(MY_JD), &my_jdownloader(email, pass, &format!("{port}@rmlx")).to_string())
}

fn write_file(path: &Path, text: &str) -> io::Result<()> {
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    options.open(path)?.write_all(text.as_bytes())
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{ffmpeg, my_jdownloader, remote_api};

    fn foreign_addresses(text: &str) -> Vec<&str> {
        text.split(|c: char| !(c.is_ascii_digit() || c == '.'))
            .filter(|token| token.bytes().filter(|b| *b == b'.').count() >= 3 && *token != "127.0.0.1")
            .collect()
    }

    #[test]
    fn the_local_api_binds_its_port_on_localhost_only() {
        let remote = remote_api(41234);
        assert_eq!(remote["deprecatedapiport"], 41234);
        assert_eq!(remote["deprecatedapienabled"], true);
        assert_eq!(remote["deprecatedapilocalhostonly"], true);
        assert_eq!(remote["externinterfaceenabled"], false);
        assert_eq!(remote["externinterfacelocalhostonly"], true);
        assert_eq!(remote["jdanywhereapienabled"], false);

        let mut texts = vec![remote.to_string(), ffmpeg(Path::new("/opt/wz/ffmpeg/bin/ffmpeg")).to_string()];
        for (email, pass) in [("a@b.c", "hunter2"), ("", "")] {
            texts.push(my_jdownloader(email, pass, "41234@rmlx").to_string());
        }
        for text in &texts {
            assert!(!text.contains("0.0.0.0"), "{text}");
            assert!(foreign_addresses(text).is_empty(), "{text}");
        }
    }

    #[test]
    fn my_jdownloader_connects_only_with_both_credentials() {
        let on = my_jdownloader("a@b.c", "hunter2", "41234@rmlx");
        assert_eq!(on["autoconnectenabledv2"], true);
        assert_eq!(on["email"], "a@b.c");
        assert_eq!(on["password"], "hunter2");
        assert_eq!(on["devicename"], "41234@rmlx");

        let off = my_jdownloader("a@b.c", "", "41234@rmlx");
        assert_eq!(off["autoconnectenabledv2"], false);
        assert!(off.get("password").is_none());
        assert!(off.get("email").is_none());
    }
}
