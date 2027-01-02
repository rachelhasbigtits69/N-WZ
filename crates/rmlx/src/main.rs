//! The `rmlx` binary: reads config and runs the chosen command. `main`: panics outside tasks exit non-zero so Docker
//! restarts; `go_home`: uses the config beside the binary when the working folder has none; `stop_signal`: waits for
//! shutdown signals.

mod app;
mod health;
mod logs;
mod migrate;
#[cfg(feature = "plugins")]
mod plugins;
mod providers;
#[cfg(feature = "web")]
mod save;
#[cfg(feature = "rclone")]
mod serve;
mod startup;
#[cfg(feature = "test-mode")]
mod test_mode;
mod update;
mod version;

use std::backtrace::Backtrace;
use std::io::Write as _;
use std::path::Path;
#[cfg(feature = "test-mode")]
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;
use std::{env, io};

#[cfg(feature = "test-mode")]
use anyhow::Context;
use tracing::{error, warn};

const DATA: &str = "data";
const DOWNLOADS: &str = "downloads";
const CONFIG: &str = "config.toml";
enum Command {
    Run,
    Migrate(migrate::Flags),
    #[cfg(feature = "test-mode")]
    TestTask(test_mode::TestTask),
    #[cfg(feature = "test-mode")]
    TestServe(PathBuf),
    #[cfg(feature = "test-mode")]
    TestFile(String, String),
    #[cfg(feature = "test-mode")]
    TestPanic,
    #[cfg(feature = "test-mode")]
    TestRestart,
}

fn main() -> anyhow::Result<ExitCode> {
    #[cfg(windows)]
    go_home()?;
    let unconfined = rmlx_tools::process::harden_self()?;
    let mut args = env::args_os().skip(1);
    let command = match args.next() {
        None => Command::Run,
        Some(command) if command == "health" => {
            let checked = health::check(&health::file(Path::new(DATA)), health::now());
            return Ok(checked.map_or_else(
                |why| {
                    eprintln!("unhealthy: {why}");
                    ExitCode::FAILURE
                },
                |()| ExitCode::SUCCESS,
            ));
        }
        Some(command) if command == "--version" => {
            writeln!(io::stdout(), "{}", version::line())?;
            return Ok(ExitCode::SUCCESS);
        }
        Some(command) if command == "rollback" => {
            let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
            let database = runtime.block_on(update::rollback(Path::new(DATA)))?;
            writeln!(io::stdout(), "rolled back; the replaced binary is now rmlx.bak")?;
            if database {
                writeln!(
                    io::stdout(),
                    "the database of before the update is back; the newer one is data/cache.db.new"
                )?;
            }
            return Ok(ExitCode::SUCCESS);
        }
        Some(command) if command == "migrate" => {
            Command::Migrate(migrate::Flags::parse(args.by_ref().filter_map(|a| a.into_string().ok()))?)
        }
        #[cfg(feature = "test-mode")]
        Some(command) if command == "test-task" => {
            Command::TestTask(test_mode::TestTask::parse(args.by_ref().filter_map(|a| a.into_string().ok()))?)
        }
        #[cfg(feature = "test-mode")]
        Some(command) if command == "test-serve" => {
            Command::TestServe(args.next().map(PathBuf::from).context("usage: rmlx test-serve <token file>")?)
        }
        #[cfg(feature = "test-mode")]
        Some(command) if command == "test-file" => {
            let mut text = args.by_ref().filter_map(|a| a.into_string().ok());
            let usage = "usage: rmlx test-file <name> <path>";
            Command::TestFile(text.next().context(usage)?, text.next().context(usage)?)
        }
        #[cfg(feature = "test-mode")]
        Some(command) if command == "test-panic" => Command::TestPanic,
        #[cfg(feature = "test-mode")]
        Some(command) if command == "test-restart" => Command::TestRestart,
        Some(other) => {
            anyhow::bail!(
                "unknown command {other:?}: run `rmlx`, `rmlx --version`, `rmlx health`, `rmlx migrate` or `rmlx rollback`"
            )
        }
    };
    let level = logs::init(&Path::new(DATA).join("logs"))?;
    if let Some(why) = unconfined {
        warn!("{why}");
    }
    std::panic::set_hook(Box::new(|panic| {
        let backtrace = Backtrace::force_capture();
        error!(%backtrace, "{panic}");
    }));
    let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build()?;
    let ran = runtime.block_on(app::run(&level, command));
    runtime.shutdown_timeout(Duration::from_secs(1));
    ran
}

#[cfg(windows)]
fn go_home() -> io::Result<()> {
    let exe = env::current_exe()?;
    match exe.parent() {
        Some(home) if !Path::new(CONFIG).exists() && home.join(CONFIG).is_file() => env::set_current_dir(home),
        _ => Ok(()),
    }
}

async fn stop_signal() -> io::Result<()> {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut term = signal(SignalKind::terminate())?;
        tokio::select! {
            interrupted = tokio::signal::ctrl_c() => interrupted,
            _ = term.recv() => Ok(()),
        }
    }
    #[cfg(windows)]
    {
        use tokio::signal::windows::{ctrl_break, ctrl_close, ctrl_shutdown};
        let (mut close, mut brk, mut shutdown) = (ctrl_close()?, ctrl_break()?, ctrl_shutdown()?);
        tokio::select! {
            interrupted = tokio::signal::ctrl_c() => interrupted,
            _ = close.recv() => Ok(()),
            _ = brk.recv() => Ok(()),
            _ = shutdown.recv() => Ok(()),
        }
    }
}
