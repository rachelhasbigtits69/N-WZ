//! Tests on Linux that confined tools and daemons reach only their own folders, not the bot's files.

#![cfg(test)]

use std::env;
use std::path::Path;

const MODE: &str = "rmlx-helper:";

#[test]
fn helper() {
    if !env::args().any(|arg| arg.starts_with(MODE)) {
        return;
    }
    println!();
    let daemon = env::args().any(|arg| arg == format!("{MODE}daemon"));
    if !daemon {
        let mut go = String::new();
        std::io::stdin().read_line(&mut go).unwrap();
    }
    for arg in env::args() {
        if let Some(path) = arg.strip_prefix("read:") {
            println!("out:read {path} {}", std::fs::read(path).is_ok());
        } else if let Some(path) = arg.strip_prefix("write:") {
            println!("out:write {path} {}", std::fs::write(path, "x").is_ok());
        }
    }
    if daemon {
        daemon_report();
        return;
    }
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let limits = std::fs::read_to_string("/proc/self/limits").unwrap_or_default();
    for line in status.lines().filter(|l| l.starts_with("NoNewPrivs")).chain(limits.lines()) {
        let limits = ["NoNewPrivs", "Max open files", "Max processes", "Max address space"];
        if limits.iter().any(|limit| line.starts_with(limit)) {
            println!("out:{}", line.split_whitespace().collect::<Vec<_>>().join(" "));
        }
    }
}

fn daemon_report() {
    let config = env::args().find_map(|arg| arg.strip_prefix("config:").map(str::to_owned)).unwrap();
    let port = std::fs::read_to_string(config).unwrap();
    let report: Vec<String> = env::args()
        .filter_map(|arg| arg.strip_prefix("read:").map(|path| format!("{path} {}", std::fs::read(path).is_ok())))
        .collect();
    std::fs::write("report", report.join("\n")).unwrap();
    let listener = std::net::TcpListener::bind(("127.0.0.1", port.parse().unwrap())).unwrap();
    for _ in listener.incoming() {}
}

fn landlock() -> Option<()> {
    let warning = rmlx_tools::process::harden_self().unwrap();
    match warning {
        None => Some(()),
        Some(why) if env::var_os("RMLX_REQUIRE_LANDLOCK").is_some_and(|v| v == "1") => panic!("{why}"),
        Some(why) => {
            eprintln!("skipped: {why}");
            None
        }
    }
}

fn helper_args(paths: &[String]) -> Vec<std::ffi::OsString> {
    helper_mode("probe", paths)
}

fn helper_mode(mode: &str, paths: &[String]) -> Vec<std::ffi::OsString> {
    let mut args: Vec<String> = ["--exact", "helper", "--nocapture"].map(String::from).to_vec();
    args.push(format!("{MODE}{mode}"));
    args.extend(paths.iter().cloned());
    args.into_iter().map(Into::into).collect()
}

async fn probe(dir: &Path, paths: &[String]) -> Vec<String> {
    use std::sync::{Arc, Mutex};
    let seen = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&seen);
    let run = rmlx_tools::process::Run {
        args: helper_args(paths),
        stdin: b"go\n".to_vec(),
        ..rmlx_tools::process::Run::new(env::current_exe().unwrap(), dir)
    };
    let finished = rmlx_tools::process::run(run, move |line| {
        if let Some(line) = line.strip_prefix("out:") {
            sink.lock().unwrap().push(line.to_owned());
        }
    })
    .await
    .unwrap();
    assert!(finished.status.success(), "{}", finished.stderr);
    Arc::try_unwrap(seen).unwrap().into_inner().unwrap()
}

#[cfg_attr(not(target_os = "linux"), ignore = "Landlock is Linux-only")]
#[tokio::test]
async fn a_tool_reaches_its_task_folder_and_nothing_of_the_bot() {
    if landlock().is_none() {
        return;
    }
    let work = tempfile::tempdir().unwrap();
    let (root, task) = (work.path(), work.path().join("downloads/1"));
    std::fs::create_dir_all(root.join("data")).unwrap();
    std::fs::create_dir_all(&task).unwrap();
    std::fs::write(root.join("config.toml"), "BOT_TOKEN = \"1:x\"").unwrap();
    std::fs::write(root.join("data/cache.db"), "store").unwrap();
    std::fs::write(task.join("in.txt"), "input").unwrap();
    let path = |p: &Path| p.display().to_string();
    let paths = [
        format!("read:{}", path(&root.join("config.toml"))),
        format!("read:{}", path(&root.join("data/cache.db"))),
        format!("read:/proc/{}/environ", std::process::id()),
        format!("read:{}", path(&task.join("in.txt"))),
        format!("write:{}", path(&root.join("escape.txt"))),
        format!("write:{}", path(&task.join("out.txt"))),
    ];
    let seen = probe(&task, &paths).await;
    let memory = rmlx_tools::process::Run::new("", "").memory.unwrap();
    let want: Vec<String> = paths
        .iter()
        .zip(["false", "false", "false", "true", "false", "true"])
        .map(|(arg, ok)| format!("{} {ok}", arg.replacen(':', " ", 1)))
        .chain(["NoNewPrivs: 1", "Max processes 512 512 processes", "Max open files 4096 4096 files"].map(String::from))
        .chain([format!("Max address space {memory} {memory} bytes")])
        .collect();
    assert_eq!(seen, want);
}

#[cfg_attr(not(target_os = "linux"), ignore = "Landlock is Linux-only")]
#[tokio::test]
async fn a_daemon_reaches_its_state_folder_and_not_the_bot() {
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use rmlx_tools::process::Run;
    use rmlx_tools::{Spec, Supervisor};

    if landlock().is_none() {
        return;
    }
    let work = tempfile::tempdir().unwrap();
    let root = work.path().to_owned();
    std::fs::create_dir_all(root.join("data/run")).unwrap();
    std::fs::create_dir_all(root.join("downloads")).unwrap();
    std::fs::write(root.join("config.toml"), "BOT_TOKEN = \"1:x\"").unwrap();
    std::fs::write(root.join("data/cache.db"), "store").unwrap();
    let (config_toml, cache) = (root.join("config.toml"), root.join("data/cache.db"));
    let spec = Spec {
        name: "fake".into(),
        config: Box::new(|port, _| port.to_string()),
        command: Box::new(move |_, config| {
            let paths = [
                format!("config:{}", config.display()),
                format!("read:{}", config.display()),
                format!("read:{}", config_toml.display()),
                format!("read:{}", cache.display()),
            ];
            Run { args: helper_mode("daemon", &paths), ..Run::new(env::current_exe().unwrap(), "") }
        }),
        idle_stop: Duration::ZERO,
    };
    let supervisor = Supervisor::new(spec, root.join("data/run"), root.join("downloads"), Arc::new(Instant::now));
    let _lease = supervisor.acquire().await.unwrap();
    let state = root.join("data/run/fake");
    let report = std::fs::read_to_string(state.join("report")).unwrap();
    let conf = state.join("fake.conf");
    let want = [(&conf, true), (&root.join("config.toml"), false), (&root.join("data/cache.db"), false)]
        .map(|(path, ok)| format!("{} {ok}", path.display()))
        .join("\n");
    assert_eq!(report, want);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(conf).unwrap().permissions().mode() & 0o777, 0o600);
    }
}
