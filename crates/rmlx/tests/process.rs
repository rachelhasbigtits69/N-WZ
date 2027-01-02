//! Tests of the binary as a process: health, signals, panics, restart, test commands, cancelled downloads, and
//! tasks kept while Telegram doesn't start.

#![cfg(test)]

use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use rmlx_engine::runtime::lifecycle::persist;
use rmlx_store::StoredTask;
use rmlx_types::{Destination, EngineHint, Origin, Source, State, TaskId, TaskOptions, TaskSpec, UserId};

fn rmlx(dir: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_rmlx"));
    command.current_dir(dir).env("DISABLE_PLUGINS", "true").stdout(Stdio::null()).stderr(Stdio::null());
    for key in ["DATABASE_URL", "BOT_TOKEN", "TELEGRAM_API", "TELEGRAM_HASH", "USER_SESSION_STRING"] {
        command.env_remove(key);
    }
    command
}

fn healthy(dir: &Path) -> bool {
    rmlx(dir).arg("health").status().unwrap().success()
}

fn started(dir: &Path, env: &[(&str, &str)]) -> Child {
    let bot = rmlx(dir).envs(env.iter().copied()).spawn().unwrap();
    let start = Instant::now();
    while !healthy(dir) {
        assert!(start.elapsed() < Duration::from_secs(20), "health never passed");
        std::thread::sleep(Duration::from_millis(100));
    }
    bot
}

#[cfg(any(unix, feature = "test-mode"))]
fn exited(bot: &mut Child) -> std::process::ExitStatus {
    let start = Instant::now();
    loop {
        if let Some(status) = bot.try_wait().unwrap() {
            return status;
        }
        assert!(start.elapsed() < Duration::from_secs(25), "the bot didn't stop");
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[cfg(any(unix, feature = "test-mode"))]
fn log(dir: &Path) -> String {
    std::fs::read_to_string(dir.join("data/logs/rmlx.log")).unwrap()
}

#[test]
fn version_names_the_build_and_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let output = rmlx(dir.path()).arg("--version").stdout(Stdio::piped()).output().unwrap();
    assert!(output.status.success());
    let line = String::from_utf8(output.stdout).unwrap();
    let line = line.trim_end();
    assert!(line.starts_with(&format!("rmlx {} ", env!("CARGO_PKG_VERSION"))), "{line}");
    let features = line.rsplit_once(" (").unwrap().1.strip_suffix(')').unwrap();
    let listed = |name: &str| features.split(", ").any(|feature| feature == name);
    assert_eq!(listed("mongo"), cfg!(feature = "mongo"));
    assert_eq!(listed("test-mode"), cfg!(feature = "test-mode"));
    assert!(!dir.path().join("data").exists(), "it returns before logs are opened");
}

#[tokio::test]
async fn unfinished_tasks_stay_for_the_next_start_when_the_telegram_clients_dont_start() {
    let dir = tempfile::tempdir().unwrap();
    let (data, folder) = (dir.path().join("data"), dir.path().join("downloads/1"));
    std::fs::create_dir_all(&data).unwrap();
    std::fs::create_dir_all(&folder).unwrap();
    let spec = TaskSpec {
        owner: UserId(1),
        origin: Origin::Api { token: 1 },
        source: Source::Magnet("magnet:?xt=urn:btih:abc".into()),
        engine: EngineHint::Auto,
        opts: TaskOptions::default(),
        dest: Destination::Mega,
    };
    let store = rmlx_store::open(&data, None, "rmlx").await.unwrap();
    persist(&*store, TaskId(1), &spec, State::Downloading, 0, None).await.unwrap();
    store.close().await;
    drop(store);

    let telegram = [("BOT_TOKEN", "1:x"), ("TELEGRAM_API", "1"), ("TELEGRAM_HASH", "x"), ("TG_PROXY", "nonsense")];
    let output = rmlx(dir.path()).envs(telegram).stderr(Stdio::piped()).output().unwrap();
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success() && error.contains("starting the Telegram clients"), "{error}");

    let store = rmlx_store::open(&data, None, "rmlx").await.unwrap();
    assert_eq!(store.load_all::<StoredTask>().await.unwrap().len(), 1, "nobody was told about the task yet");
    assert!(folder.exists());
}

#[test]
fn health_passes_only_once_the_bot_runs() {
    let dir = tempfile::tempdir().unwrap();
    assert!(!healthy(dir.path()), "nothing is running");
    let mut bot = started(dir.path(), &[]);
    bot.kill().unwrap();
    bot.wait().unwrap();
}

#[cfg(feature = "web")]
#[test]
fn port_serves_health() {
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};

    let dir = tempfile::tempdir().unwrap();
    let held = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = held.local_addr().unwrap().port();
    drop(held);
    let mut bot = started(dir.path(), &[("PORT", &port.to_string())]);

    let mut stream = None;
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(5) {
        match TcpStream::connect(("127.0.0.1", port)) {
            Ok(connected) => {
                stream = Some(connected);
                break;
            }
            Err(_) => std::thread::sleep(Duration::from_millis(100)),
        }
    }
    let mut stream = stream.expect("the web server never listened");
    stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    stream.write_all(b"GET /health HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n").unwrap();
    let mut reply = Vec::new();
    stream.read_to_end(&mut reply).unwrap();
    assert!(reply.starts_with(b"HTTP/1.1 200"), "the port didn't serve health: {}", String::from_utf8_lossy(&reply));

    bot.kill().unwrap();
    bot.wait().unwrap();
}

#[cfg(all(feature = "test-mode", feature = "web"))]
#[test]
fn test_serve_mints_a_token_the_api_takes() {
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};

    let dir = tempfile::tempdir().unwrap();
    let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port().to_string();
    let file = dir.path().join("token");
    let mut bot = rmlx(dir.path())
        .arg("test-serve")
        .arg(&file)
        .envs([("OWNER_ID", "1"), ("PORT", port.as_str())])
        .spawn()
        .unwrap();
    let start = Instant::now();
    while !healthy(dir.path()) {
        assert!(start.elapsed() < Duration::from_secs(20), "health never passed");
        std::thread::sleep(Duration::from_millis(100));
    }
    let token = std::fs::read_to_string(&file).unwrap();
    assert!(token.starts_with("rmlx_"), "{token}");
    let mut stream = TcpStream::connect(("127.0.0.1", port.parse::<u16>().unwrap())).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    let request = format!(
        "GET /api/v1/tasks HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer {token}\r\nConnection: close\r\n\r\n"
    );
    stream.write_all(request.as_bytes()).unwrap();
    let mut reply = String::new();
    stream.read_to_string(&mut reply).unwrap();
    assert!(reply.starts_with("HTTP/1.1 200") && reply.ends_with("[]"), "{reply}");
    bot.kill().unwrap();
    bot.wait().unwrap();
}

#[cfg(unix)]
#[test]
fn sigterm_and_sigint_run_the_shutdown_sequence() {
    for signal in ["-TERM", "-INT"] {
        let dir = tempfile::tempdir().unwrap();
        let mut bot = started(dir.path(), &[]);
        assert!(Command::new("kill").args([signal, &bot.id().to_string()]).status().unwrap().success());
        assert!(exited(&mut bot).success(), "{signal}");
        let log = log(dir.path());
        assert!(log.contains("shutting down") && log.contains("shut down"), "{signal}: {log}");
    }
}

#[cfg(feature = "test-mode")]
#[test]
fn a_panic_in_the_main_loop_is_logged_with_a_backtrace_and_exits_non_zero() {
    let dir = tempfile::tempdir().unwrap();
    let mut bot = rmlx(dir.path()).arg("test-panic").spawn().unwrap();
    assert!(!exited(&mut bot).success());
    let log = log(dir.path());
    assert!(log.contains("test-panic: a panic in the main loop") && log.contains("backtrace="), "{log}");
}

#[cfg(feature = "test-mode")]
#[test]
fn a_restart_request_runs_the_shutdown_sequence_and_exits_3() {
    let dir = tempfile::tempdir().unwrap();
    let mut bot = rmlx(dir.path()).arg("test-restart").spawn().unwrap();
    assert_eq!(exited(&mut bot).code(), Some(3), "{}", log(dir.path()));
    let log = log(dir.path());
    assert!(log.contains("restart asked for") && log.contains("shutting down") && log.contains("shut down"), "{log}");
}

#[cfg(feature = "test-mode")]
fn serve_once(body: &'static [u8]) -> String {
    use std::io::{BufRead, BufReader, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/file.bin", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut request = BufReader::new(stream);
        let mut line = String::new();
        while request.read_line(&mut line).unwrap() > 2 {
            line.clear();
        }
        let mut stream = request.into_inner();
        write!(
            stream,
            "HTTP/1.1 200 OK
Content-Length: {}
Connection: close

",
            body.len()
        )
        .unwrap();
        stream.write_all(body).unwrap();
    });
    url
}

#[cfg(feature = "test-mode")]
fn empty(folder: std::path::PathBuf) -> bool {
    std::fs::read_dir(folder).map_or(true, |entries| entries.count() == 0)
}

#[cfg(feature = "test-mode")]
fn serve_stalled(length: usize) -> String {
    use std::io::{BufRead, BufReader, Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/big.bin", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut request = BufReader::new(stream);
        let mut line = String::new();
        while request.read_line(&mut line).unwrap() > 2 {
            line.clear();
        }
        let mut stream = request.into_inner();
        write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {length}\r\n\r\n").unwrap();
        stream.write_all(&vec![b'x'; length / 2]).unwrap();
        let _ = stream.read(&mut [0; 1]);
    });
    url
}

#[cfg(feature = "test-mode")]
#[test]
fn a_cancelled_http_download_takes_the_cancel_time_and_leaves_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let start = Instant::now();
    let stalled = serve_stalled(1_000_000);
    let mut bot = rmlx(dir.path())
        .args(["test-task", stalled.as_str(), "--cancel-after", "1"])
        .env("OWNER_ID", "7")
        .spawn()
        .unwrap();
    assert!(exited(&mut bot).success(), "{}", log(dir.path()));
    let log = log(dir.path());
    assert!(log.contains("test task cancelled"), "{log}");
    assert!(start.elapsed() < Duration::from_secs(20), "the cancel didn't cut the stall");
    assert!(empty(dir.path().join("downloads")), "downloads/ still holds the task's folder");
    assert!(empty(dir.path().join("output")), "output/ holds a kept file");
}

#[cfg(all(feature = "test-mode", feature = "torrent"))]
fn silent_peer_magnet() -> String {
    use std::io::Read;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        let (mut peer, _) = listener.accept().unwrap();
        let mut buf = [0; 1024];
        while peer.read(&mut buf).is_ok_and(|n| n > 0) {}
    });
    format!("magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567&x.pe=127.0.0.1:{port}")
}

#[cfg(all(feature = "test-mode", feature = "torrent"))]
#[test]
fn a_cancelled_torrent_download_takes_the_cancel_time_and_leaves_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let start = Instant::now();
    let mut bot = rmlx(dir.path())
        .args(["test-task", silent_peer_magnet().as_str(), "--cancel-after", "1"])
        .env("OWNER_ID", "7")
        .env("RMLX_TEST_NO_DHT", "1")
        .spawn()
        .unwrap();
    assert!(exited(&mut bot).success(), "{}", log(dir.path()));
    let log = log(dir.path());
    assert!(log.contains("test task cancelled"), "{log}");
    assert!(start.elapsed() < Duration::from_secs(20), "the cancel didn't cut the peer wait");
    assert!(empty(dir.path().join("downloads")), "downloads/ still holds the task's folder");
    assert!(empty(dir.path().join("output")), "output/ holds a kept file");
}

#[cfg(feature = "test-mode")]
#[test]
fn the_test_command_downloads_through_http_and_keeps_its_output() {
    let body: &[u8] = b"the fetched body, kept by the test uploader
";
    let dir = tempfile::tempdir().unwrap();
    let mut bot = rmlx(dir.path()).args(["test-task", &serve_once(body)]).env("OWNER_ID", "7").spawn().unwrap();
    assert!(exited(&mut bot).success(), "{}", log(dir.path()));
    assert!(log(dir.path()).contains("test task done"));
    assert_eq!(std::fs::read(dir.path().join("output/file.bin")).unwrap(), body);
}
