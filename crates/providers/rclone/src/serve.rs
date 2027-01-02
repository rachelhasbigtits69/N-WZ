//! `rclone serve http` behind a supervised daemon, serving the "Rclone Link". Password goes in the environment, never
//! argv; without one it binds localhost only; `[combine]` is added only to the daemon's config copy. `spec`,
//! `run_parts`, `link`, `quote`, `with_combine`.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use rmlx_tools::cpu::{self, CpuLimit};
use rmlx_tools::process::Run;
use rmlx_tools::{Host, Spec};
use rmlx_types::{Link, LinkKind, OptionValue, Settings};

const PORT: i64 = 8081;

#[must_use]
pub fn spec(host: &Host, conf: String) -> Option<Spec> {
    if conf.is_empty() || setting(&*host.settings, "RCLONE_SERVE_URL").is_empty() {
        return None;
    }
    let program = host.tools.find("rclone").unwrap_or_else(|| "rclone".into());
    let settings = Arc::clone(&host.settings);
    Some(Spec {
        name: "rclone-serve".into(),
        config: Box::new(move |_, _| with_combine(&conf)),
        command: Box::new(move |port, conf| {
            let (args, env) = run_parts(&*settings, port, conf);
            Run {
                args: args.into_iter().map(Into::into).collect(),
                env: env.into_iter().map(|(k, v)| (k.into(), v.into())).collect(),
                cpu: CpuLimit { cpus: cpu::for_daemons(&*settings), nice: 0, cap: None },
                ..Run::new(program.clone(), "")
            }
        }),
        idle_stop: Duration::ZERO,
    })
}

fn run_parts(settings: &dyn Settings, port: u16, conf: &Path) -> (Vec<String>, Vec<(String, String)>) {
    let user = setting(settings, "RCLONE_SERVE_USER");
    let pass = setting(settings, "RCLONE_SERVE_PASS");
    let serve_port = match settings.get("RCLONE_SERVE_PORT") {
        Some(OptionValue::Int(port)) if (1..=65535).contains(&port) => port,
        _ => PORT,
    };
    let (bind, env) = if user.is_empty() || pass.is_empty() {
        tracing::warn!(
            "rclone serve has no user and password, so it binds 127.0.0.1 only, reachable through a reverse proxy"
        );
        ("127.0.0.1", Vec::new())
    } else {
        ("", vec![("RCLONE_USER".into(), user), ("RCLONE_PASS".into(), pass)])
    };
    let config = std::path::absolute(conf).unwrap_or_else(|_| conf.to_path_buf()).to_string_lossy().into_owned();
    let args = vec![
        "serve".into(),
        "http".into(),
        "--config".into(),
        config,
        "--no-modtime".into(),
        "combine:".into(),
        "--addr".into(),
        format!("127.0.0.1:{port}"),
        "--addr".into(),
        format!("{bind}:{serve_port}"),
        "--vfs-cache-mode".into(),
        "full".into(),
        "--vfs-cache-max-age".into(),
        "1m0s".into(),
        "--buffer-size".into(),
        "64M".into(),
        "-v".into(),
    ];
    (args, env)
}

pub(crate) fn link(bot: &dyn Settings, own: bool, remote: &str, path: &str, folder: bool) -> Option<Link> {
    let base = setting(bot, "RCLONE_SERVE_URL");
    if own || base.is_empty() {
        return None;
    }
    let mut url = format!("{base}/{remote}/{}", quote(path));
    if folder {
        url.push('/');
    }
    Some(Link { name: "Rclone Link".into(), url, kind: LinkKind::Rclone, size: None })
}

fn quote(path: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(path.len());
    for &byte in path.as_bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'-' | b'~' | b'/') {
            out.push(char::from(byte));
        } else {
            out.push('%');
            out.push(char::from(HEX[usize::from(byte >> 4)]));
            out.push(char::from(HEX[usize::from(byte & 0x0f)]));
        }
    }
    out
}

fn with_combine(conf: &str) -> String {
    let remotes = sections(conf);
    if remotes.contains(&"combine") {
        return conf.to_owned();
    }
    let upstreams = remotes.iter().map(|name| format!("{name}={name}:")).collect::<Vec<_>>().join(" ");
    format!("{conf}\n[combine]\ntype = combine\nupstreams = {upstreams}\n")
}

fn sections(conf: &str) -> Vec<&str> {
    conf.lines()
        .map(str::trim)
        .filter(|line| !line.starts_with(['#', ';']))
        .filter_map(|line| line.strip_prefix('[').and_then(|line| line.strip_suffix(']')))
        .map(str::trim)
        .collect()
}

fn setting(settings: &dyn Settings, key: &str) -> String {
    match settings.get(key) {
        Some(OptionValue::Str(value)) => value,
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use rmlx_types::{LinkKind, OptionValue, Settings};

    use super::{link, run_parts};

    struct With(Vec<(&'static str, OptionValue)>);

    impl Settings for With {
        fn get(&self, key: &str) -> Option<OptionValue> {
            self.0.iter().find(|(k, _)| *k == key).map(|(_, v)| v.clone())
        }
    }

    #[test]
    fn serve_binds_loopback_without_auth_and_never_puts_the_password_on_the_command_line() {
        let both = With(vec![
            ("RCLONE_SERVE_URL", OptionValue::Str("http://1.2.3.4:8081".into())),
            ("RCLONE_SERVE_USER", OptionValue::Str("owner".into())),
            ("RCLONE_SERVE_PASS", OptionValue::Str("s3cret".into())),
        ]);
        let (args, env) = run_parts(&both, 49152, Path::new("rclone-serve.conf"));
        let addr = |wanted: &str| args.windows(2).any(|pair| pair[0] == "--addr" && pair[1] == wanted);
        assert!(addr("127.0.0.1:49152") && addr(":8081"));
        assert!(env.iter().any(|(k, v)| k == "RCLONE_PASS" && v == "s3cret"));
        assert!(env.iter().any(|(k, v)| k == "RCLONE_USER" && v == "owner"));
        assert!(!args.iter().any(|arg| arg.contains("s3cret")));

        let user_only = With(vec![
            ("RCLONE_SERVE_URL", OptionValue::Str("http://1.2.3.4:8081".into())),
            ("RCLONE_SERVE_USER", OptionValue::Str("owner".into())),
        ]);
        let (args, env) = run_parts(&user_only, 49152, Path::new("rclone-serve.conf"));
        assert!(args.windows(2).any(|pair| pair[0] == "--addr" && pair[1] == "127.0.0.1:8081"));
        assert!(env.is_empty());
    }

    #[test]
    fn the_link_quotes_the_path_and_skips_the_users_own_config() {
        let bot = With(vec![("RCLONE_SERVE_URL", OptionValue::Str("http://1.2.3.4:8081".into()))]);
        let first = link(&bot, false, "gd", "Films/a b.mkv", false);
        assert_eq!(
            first.map(|l| (l.url, l.kind)),
            Some(("http://1.2.3.4:8081/gd/Films/a%20b.mkv".into(), LinkKind::Rclone))
        );
        assert_eq!(
            link(&bot, false, "gd", "Films/a b", true).map(|l| l.url),
            Some("http://1.2.3.4:8081/gd/Films/a%20b/".into())
        );
        assert_eq!(link(&bot, true, "gd", "Films/a b.mkv", false), None);
        assert_eq!(link(&With(vec![]), false, "gd", "Films/a b.mkv", false), None);
    }
}
