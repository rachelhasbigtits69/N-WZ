//! Tests the process runner: clean environment, piping, tree killing on cancel and timeout, and CPU limits.

use std::ffi::OsString;
use std::io::Read;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use std::{env, thread};

use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};

use bytes::Bytes;
use futures_util::StreamExt;

use super::{Error, Output, Run, TOOL_LIMIT, run, run_fed};

const MODE: &str = "rmlx-helper:";

#[test]
fn helper() {
    let Some(mode) = env::args().find_map(|arg| arg.strip_prefix(MODE).map(str::to_owned)) else {
        return;
    };
    println!();
    match mode.as_str() {
        "env" => env::vars_os().for_each(|(key, _)| println!("out:{}", key.to_string_lossy())),
        "echo" => {
            print!("out:a\r\nout:b\nout: 5%out: 10%\n");
            let mut stdin = String::new();
            std::io::stdin().read_to_string(&mut stdin).unwrap();
            println!("out:stdin={stdin}");
        }
        "count" => {
            let mut bytes = Vec::new();
            std::io::stdin().read_to_end(&mut bytes).unwrap();
            let sum = bytes
                .iter()
                .enumerate()
                .fold(0u64, |a, (i, b)| a.wrapping_mul(31).wrapping_add(u64::from(*b) ^ i as u64));
            println!("out:len={} sum={sum}", bytes.len());
        }
        "tree" => {
            let mut grandchild = std::process::Command::new(env::current_exe().unwrap())
                .args(["--exact", "process::tests::helper", "--nocapture", &format!("{MODE}sleep")])
                .spawn()
                .unwrap();
            println!("out:pid={}", grandchild.id());
            grandchild.wait().unwrap();
        }
        "sleep" => thread::sleep(Duration::from_secs(120)),
        "cpu" => {
            #[cfg(target_os = "linux")]
            {
                let status = std::fs::read_to_string("/proc/self/status").unwrap();
                let cpus = status.lines().find(|line| line.starts_with("Cpus_allowed_list")).unwrap();
                println!("out:{}", cpus.split_whitespace().last().unwrap());
                println!("out:nice={}", rustix::process::getpriority_process(None).unwrap());
            }
            #[cfg(windows)]
            {
                let (mask, _) =
                    win32job::utils::get_process_affinity_mask(win32job::utils::get_current_process()).unwrap();
                println!("out:mask={mask}");
            }
        }
        other => panic!("unknown helper mode {other}"),
    }
}

fn helper_run(mode: &str, dir: &std::path::Path) -> Run {
    let args = ["--exact", "process::tests::helper", "--nocapture", &format!("{MODE}{mode}")];
    Run { args: args.iter().map(Into::into).collect(), ..Run::new(env::current_exe().unwrap(), dir) }
}

async fn lines(run: Run) -> Result<Vec<String>, Error> {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&seen);
    run_out(run, move |line| sink.lock().unwrap().push(line.to_owned())).await?;
    Ok(Arc::try_unwrap(seen).unwrap().into_inner().unwrap())
}

async fn run_out(run: Run, on_output: impl FnMut(&str) + Send) -> Result<(), Error> {
    let finished = super::run(run, on_output).await?;
    assert!(finished.status.success(), "{}", finished.stderr);
    Ok(())
}

fn ours(lines: Vec<String>) -> Vec<String> {
    lines.into_iter().filter_map(|line| line.strip_prefix("out:").map(str::to_owned)).collect()
}

#[test]
fn a_relative_folder_reaches_the_child_as_an_absolute_path() {
    let env = super::env::clean(&helper_run("env", std::path::Path::new("data/run")));
    let absolute = |name: &str| env.iter().any(|(key, value)| key == name && std::path::Path::new(value).is_absolute());
    assert!(absolute("HOME") && absolute("TMPDIR"));
}

#[tokio::test]
async fn the_environment_is_clean() {
    let tmp = tempfile::tempdir().unwrap();
    let mut names = ours(lines(helper_run("env", tmp.path())).await.unwrap());
    names.sort();
    let mut want = vec!["HOME", "LANG", "PATH", "TMPDIR"];
    if cfg!(windows) {
        want.extend(["COMSPEC", "PATHEXT", "PROCESSOR_ARCHITECTURE", "SystemRoot", "TEMP", "TMP"]);
    }
    want.sort_unstable();
    assert_eq!(names, want, "BOT_TOKEN, DATABASE_URL and the rest of the bot's environment stay out");
}

#[tokio::test]
async fn lines_percent_chunks_and_stdin_round_trip() {
    let tmp = tempfile::tempdir().unwrap();
    let echo = Run { stdin: b"pw".to_vec(), ..helper_run("echo", tmp.path()) };
    assert_eq!(ours(lines(echo.clone()).await.unwrap()), ["a", "b", " 5%out: 10%", "stdin=pw"]);
    let percent = Run { output: Output::Percent, ..echo };
    assert_eq!(ours(lines(percent).await.unwrap()), ["a", "b", " 5%", " 10%", "stdin=pw"]);
}

#[tokio::test]
async fn a_fed_stream_reaches_stdin_whole() {
    let tmp = tempfile::tempdir().unwrap();
    let bytes: Vec<u8> = (0..3 * 1024 * 1024).map(|i| (i % 253) as u8).collect();
    let sum =
        bytes.iter().enumerate().fold(0u64, |a, (i, b)| a.wrapping_mul(31).wrapping_add(u64::from(*b) ^ i as u64));
    let pieces: Vec<Bytes> = bytes.chunks(64 * 1024).map(|piece| Bytes::from(piece.to_vec())).collect();
    let input = futures_util::stream::iter(pieces.into_iter().map(Ok::<_, rmlx_types::StreamError>)).boxed();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&seen);
    let finished = run_fed(helper_run("count", tmp.path()), input, move |line| {
        sink.lock().unwrap().push(line.to_owned());
    })
    .await
    .unwrap();
    assert!(finished.status.success(), "{}", finished.stderr);
    let lines = ours(Arc::try_unwrap(seen).unwrap().into_inner().unwrap());
    assert_eq!(lines, [format!("len={} sum={sum}", bytes.len())], "the whole stream reached the child's stdin");
}

fn gone(pid: u32) -> bool {
    let (mut sys, pid, deadline) =
        (System::new().unwrap(), Pid::from_u32(pid), Instant::now() + Duration::from_secs(2));
    loop {
        sys.refresh_processes_specifics(ProcessesToUpdate::Some(&[pid]), true, ProcessRefreshKind::nothing());
        if sys.process(pid).is_none_or(|p| p.status() == sysinfo::ProcessStatus::Zombie) {
            return true;
        }
        if Instant::now() > deadline {
            return false;
        }
        thread::sleep(Duration::from_millis(50));
    }
}

#[tokio::test]
async fn cancel_and_timeout_kill_the_whole_tree() {
    let tmp = tempfile::tempdir().unwrap();
    let pid = Arc::new(Mutex::new(None));
    let record = |pid: &Arc<Mutex<Option<u32>>>| {
        let pid = Arc::clone(pid);
        move |line: &str| {
            if let Some(id) = line.strip_prefix("out:pid=") {
                *pid.lock().unwrap() = id.parse().ok();
            }
        }
    };

    let cancelled = tokio::time::timeout(Duration::from_secs(3), run(helper_run("tree", tmp.path()), record(&pid)));
    assert!(cancelled.await.is_err());
    assert!(gone(pid.lock().unwrap().take().unwrap()), "the grandchild outlived the cancel");

    let limited = Run { timeout: Some(Duration::from_secs(3)), ..helper_run("tree", tmp.path()) };
    assert!(matches!(run(limited, record(&pid)).await, Err(Error::Timeout(_))));
    assert!(gone(pid.lock().unwrap().take().unwrap()), "the grandchild outlived the timeout");
}

#[tokio::test(start_paused = true)]
async fn a_run_with_no_timeout_of_its_own_ends_at_the_tool_limit() {
    let tmp = tempfile::tempdir().unwrap();
    let hung = tokio::spawn(run(helper_run("sleep", tmp.path()), |_| {}));
    tokio::task::yield_now().await;
    tokio::time::advance(TOOL_LIMIT).await;
    let ended = hung.await.unwrap();
    assert!(matches!(ended, Err(Error::Timeout(limit)) if limit == TOOL_LIMIT), "{ended:?}");
}

#[cfg(any(target_os = "linux", windows))]
#[tokio::test]
async fn the_cpu_limit_reaches_the_child() {
    let tmp = tempfile::tempdir().unwrap();
    let cpu = crate::cpu::CpuLimit { cpus: vec![0], nice: 5, cap: None };
    let seen = ours(lines(Run { cpu, ..helper_run("cpu", tmp.path()) }).await.unwrap());
    #[cfg(windows)]
    assert_eq!(seen, ["mask=1"]);
    #[cfg(target_os = "linux")]
    assert_eq!(seen, ["0".to_owned(), format!("nice={}", rustix::process::getpriority_process(None).unwrap().max(5))]);
}

#[cfg(target_os = "linux")]
#[test]
fn a_capped_run_starts_under_cpulimit() {
    let run = Run {
        args: vec!["-jar".into(), "JDownloader.jar".into()],
        cpu: crate::cpu::CpuLimit {
            cap: Some(crate::cpu::Cap { percent: 20, cpulimit: "/usr/bin/cpulimit".into(), foreground: false }),
            ..crate::cpu::CpuLimit::default()
        },
        ..Run::new("java", ".")
    };
    let (program, args) = super::command_line(&run);
    assert_eq!(program, std::path::Path::new("/usr/bin/cpulimit"));
    assert_eq!(args, ["-l", "20", "--", "java", "-jar", "JDownloader.jar"].map(OsString::from));
    let mut limitcpu = run;
    if let Some(cap) = limitcpu.cpu.cap.as_mut() {
        cap.foreground = true;
    }
    let (_, args) = super::command_line(&limitcpu);
    assert_eq!(args, ["-f", "-l", "20", "--", "java", "-jar", "JDownloader.jar"].map(OsString::from));
}

#[test]
fn an_uncapped_run_is_unchanged() {
    let run = Run { args: vec!["-jar".into(), "JDownloader.jar".into()], ..Run::new("java", ".") };
    let (program, args) = super::command_line(&run);
    assert_eq!(program, std::path::Path::new("java"));
    assert_eq!(args, ["-jar", "JDownloader.jar"].map(OsString::from));
}

#[test]
fn no_cap_without_cpulimit_or_for_zero() {
    let empty = crate::registry::Registry::default();
    assert!(crate::cpu::Cap::new(20, &empty).is_none(), "without the tool");
    let tmp = tempfile::tempdir().unwrap();
    let cpulimit = tmp.path().join("cpulimit");
    std::fs::write(&cpulimit, "").unwrap();
    let config = [("cpulimit".to_owned(), cpulimit)].into_iter().collect();
    let tools =
        crate::registry::Registry::discover(crate::registry::Roots { config, ..crate::registry::Roots::default() })
            .unwrap();
    assert!(tools.find("cpulimit").is_some());
    assert!(crate::cpu::Cap::new(0, &tools).is_none(), "zero percent");
}

#[cfg(target_os = "linux")]
#[tokio::test]
#[ignore = "needs cpulimit on PATH"]
async fn cpulimit_runs_the_program_and_dies_with_the_tree() {
    let tools = crate::registry::Registry::discover(crate::registry::Roots::system(Default::default())).unwrap();
    let cap = crate::cpu::Cap::new(20, &tools).expect("cpulimit on PATH");
    let capped = |run: Run| Run { cpu: crate::cpu::CpuLimit { cap: Some(cap.clone()), ..Default::default() }, ..run };
    let tmp = tempfile::tempdir().unwrap();

    assert_eq!(ours(lines(capped(helper_run("cpu", tmp.path()))).await.unwrap()).len(), 2, "the output came through");
    let failed = run(capped(helper_run("no-such-mode", tmp.path())), |_: &str| {}).await.unwrap();
    let status = if cap.foreground { Some(0) } else { Some(101) };
    assert_eq!(failed.status.code(), status, "the exit status, as this cpulimit gives it");

    let pid = Arc::new(Mutex::new(None));
    let seen = Arc::clone(&pid);
    let record = move |line: &str| {
        if let Some(id) = line.strip_prefix("out:pid=") {
            *seen.lock().unwrap() = id.parse::<u32>().ok();
        }
    };
    let cancelled = tokio::time::timeout(Duration::from_secs(3), run(capped(helper_run("tree", tmp.path())), record));
    assert!(cancelled.await.is_err());
    assert!(gone(pid.lock().unwrap().take().unwrap()), "the grandchild outlived the cancel");
}
