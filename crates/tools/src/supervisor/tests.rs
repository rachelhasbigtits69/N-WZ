//! Tests daemon supervision with a fake daemon: startup, crash backoff, leases, idle stop, drop and stale cleanup.

use std::env;
use std::fs;
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::{Clock, Error, Spec, Supervisor, clean_stale};
use crate::process::Run;

const FAKE: &str = "RMLX_FAKE_DAEMON";
const IDLE: Duration = Duration::from_secs(600);

#[test]
fn fake_daemon() {
    let Some(config) = env::var_os(FAKE) else {
        return;
    };
    if fs::remove_file(std::path::Path::new(&config).with_extension("update")).is_ok() {
        return;
    }
    let text = fs::read_to_string(config).unwrap();
    let (port, secret) = text.split_once(' ').unwrap();
    assert!(env::args().all(|arg| !arg.contains(secret)));
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port.parse().unwrap())).unwrap();
    for _ in listener.incoming() {}
}

fn supervisor(dir: &std::path::Path) -> (Supervisor, Arc<Mutex<Instant>>) {
    let spec = Spec {
        name: "fake".into(),
        config: Box::new(|port, secret| format!("{port} {}", secret.expose())),
        command: Box::new(|_, config| Run {
            args: ["--exact", "supervisor::tests::fake_daemon", "--nocapture"].map(Into::into).to_vec(),
            env: vec![(FAKE.into(), config.into())],
            ..Run::new(env::current_exe().unwrap(), "")
        }),
        idle_stop: IDLE,
    };
    let now = Arc::new(Mutex::new(Instant::now()));
    let clock: Clock = {
        let now = Arc::clone(&now);
        Arc::new(move || *now.lock().unwrap())
    };
    (Supervisor::new(spec, dir.into(), dir.join("downloads"), clock), now)
}

fn up(port: u16) -> bool {
    TcpStream::connect((Ipv4Addr::LOCALHOST, port)).is_ok()
}

async fn crash(sup: &Supervisor) {
    let mut state = sup.state.lock().await;
    let child = &mut state.running.as_mut().unwrap().child;
    child.kill();
    child.wait().await.unwrap();
}

#[tokio::test]
async fn starts_on_first_use_with_a_private_secret_file() {
    let tmp = tempfile::tempdir().unwrap();
    let (sup, _) = supervisor(tmp.path());
    let lease = sup.acquire().await.unwrap();
    assert!(up(lease.port()));
    assert_eq!(lease.secret().expose().len(), 32);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(tmp.path().join("fake/fake.conf")).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    let again = sup.acquire().await.unwrap();
    assert_eq!(again.port(), lease.port());
}

#[tokio::test]
async fn a_crash_is_restarted_with_backoff() {
    let tmp = tempfile::tempdir().unwrap();
    let (sup, now) = supervisor(tmp.path());
    let lease = sup.acquire().await.unwrap();
    crash(&sup).await;
    sup.tick().await.unwrap();
    assert!(matches!(sup.acquire().await, Err(Error::Backoff(_))));
    *now.lock().unwrap() += Duration::from_millis(900);
    sup.tick().await.unwrap();
    assert!(sup.state.lock().await.running.is_none());
    *now.lock().unwrap() += Duration::from_millis(100);
    sup.tick().await.unwrap();
    let port = sup.state.lock().await.running.as_ref().unwrap().port;
    assert!(up(port));

    crash(&sup).await;
    sup.tick().await.unwrap();
    *now.lock().unwrap() += Duration::from_secs(1);
    sup.tick().await.unwrap();
    assert!(sup.state.lock().await.running.is_none(), "the second backoff is 2 s");
    drop(lease);
}

fn config(dir: &std::path::Path) -> String {
    fs::read_to_string(dir.join("fake/fake.conf")).unwrap()
}

async fn restart(sup: &Supervisor, now: &Mutex<Instant>) {
    sup.tick().await.unwrap();
    *now.lock().unwrap() += Duration::from_secs(1);
    sup.tick().await.unwrap();
    assert!(sup.state.lock().await.running.is_some());
}

#[tokio::test]
async fn a_held_lease_reaches_the_restarted_daemon() {
    let tmp = tempfile::tempdir().unwrap();
    let (sup, now) = supervisor(tmp.path());
    let lease = sup.acquire().await.unwrap();
    let first = config(tmp.path());
    crash(&sup).await;
    restart(&sup, &now).await;
    assert!(up(lease.port()));
    assert_eq!(config(tmp.path()), first);
    assert_eq!(first, format!("{} {}", lease.port(), lease.secret().expose()));
}

#[tokio::test]
async fn a_held_lease_follows_a_restart_off_a_taken_port() {
    let tmp = tempfile::tempdir().unwrap();
    let (sup, now) = supervisor(tmp.path());
    let lease = sup.acquire().await.unwrap();
    let old = lease.port();
    crash(&sup).await;
    let _taken = TcpListener::bind((Ipv4Addr::LOCALHOST, old)).unwrap();
    restart(&sup, &now).await;
    assert_ne!(lease.port(), old);
    assert!(up(lease.port()));
    assert_eq!(config(tmp.path()), format!("{} {}", lease.port(), lease.secret().expose()));
}

#[tokio::test]
async fn idle_stops_it() {
    let tmp = tempfile::tempdir().unwrap();
    let (sup, now) = supervisor(tmp.path());
    let port = sup.acquire().await.unwrap().port();
    sup.tick().await.unwrap();
    *now.lock().unwrap() += IDLE - Duration::from_secs(1);
    sup.tick().await.unwrap();
    assert!(up(port));
    *now.lock().unwrap() += Duration::from_secs(1);
    sup.tick().await.unwrap();
    assert!(!up(port));
    assert!(!tmp.path().join("fake/fake.conf").exists());
    assert!(!tmp.path().join("fake.pid").exists());
}

#[tokio::test]
async fn each_short_lease_restarts_the_idle_window() {
    let tmp = tempfile::tempdir().unwrap();
    let (sup, now) = supervisor(tmp.path());
    let port = sup.acquire().await.unwrap().port();
    sup.tick().await.unwrap();
    *now.lock().unwrap() += IDLE - Duration::from_secs(1);
    drop(sup.acquire().await.unwrap());
    sup.tick().await.unwrap();
    *now.lock().unwrap() += IDLE - Duration::from_secs(1);
    sup.tick().await.unwrap();
    assert!(up(port), "stopped while its UI was in use");
    *now.lock().unwrap() += Duration::from_secs(1);
    sup.tick().await.unwrap();
    assert!(!up(port));
}

#[tokio::test]
async fn a_lease_keeps_it_up() {
    let tmp = tempfile::tempdir().unwrap();
    let (sup, now) = supervisor(tmp.path());
    let lease = sup.acquire().await.unwrap();
    sup.tick().await.unwrap();
    *now.lock().unwrap() += IDLE * 2;
    sup.tick().await.unwrap();
    assert!(up(lease.port()));
}

#[tokio::test]
async fn dropping_the_supervisor_kills_it() {
    let tmp = tempfile::tempdir().unwrap();
    let (sup, _) = supervisor(tmp.path());
    let lease = sup.acquire().await.unwrap();
    drop(sup);
    assert!(!up(lease.port()));
}

#[tokio::test]
async fn a_stale_record_is_killed_only_while_its_pid_names_the_same_process() {
    let tmp = tempfile::tempdir().unwrap();
    let (sup, _) = supervisor(tmp.path());
    let port = sup.acquire().await.unwrap().port();
    let record = tmp.path().join("fake.pid");
    let text = fs::read_to_string(&record).unwrap();
    let (pid, rest) = text.split_once(' ').unwrap();
    let (start, name) = rest.split_once(' ').unwrap();
    for reused in [format!("{pid} 1 {name}"), format!("{pid} {start} other")] {
        fs::write(&record, reused).unwrap();
        clean_stale(tmp.path()).unwrap();
        assert!(!record.exists());
        assert!(up(port));
    }
    fs::write(&record, &text).unwrap();
    clean_stale(tmp.path()).unwrap();
    assert!(!tmp.path().join("fake/fake.conf").exists());
    let mut state = sup.state.lock().await;
    let child = &mut state.running.as_mut().unwrap().child;
    let deadline = Instant::now() + Duration::from_secs(10);
    while child.try_wait().unwrap().is_none() {
        assert!(Instant::now() < deadline, "the recorded daemon was not killed");
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn no_run_folder_is_nothing_to_clean() {
    clean_stale(std::path::Path::new("absent/run")).unwrap();
}

#[tokio::test]
async fn a_daemon_that_ends_well_after_updating_itself_is_started_again() {
    let dir = tempfile::tempdir().unwrap();
    let (sup, _) = supervisor(dir.path());
    let update = dir.path().join("fake/fake.update");
    fs::create_dir_all(update.parent().unwrap()).unwrap();
    fs::write(&update, "").unwrap();
    let lease = sup.acquire().await.unwrap();
    assert!(up(lease.port()) && !update.exists());
}
