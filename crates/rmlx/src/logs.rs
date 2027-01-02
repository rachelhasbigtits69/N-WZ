//! `tracing` to stderr and size-rotated files under `data/logs/`. `init`: sets it up; `Crashes`: sends errors to the
//! crash reporter; `Rotating`: the rotating writer, which moves the live file aside first so a refused rename
//! (Windows) shifts nothing.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use tracing::{Event, Level as Severity, Subscriber};
use tracing_subscriber::filter::LevelFilter;
use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::layer::{Context, Layer, SubscriberExt};
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::{Registry, fmt, reload};

const MAX_SIZE: u64 = 10 * 1024 * 1024;
const KEEP: usize = 4;

pub type Level = reload::Handle<LevelFilter, Registry>;

pub fn init(dir: &Path) -> anyhow::Result<Level> {
    let (filter, level) = reload::Layer::new(LevelFilter::INFO);
    let file = Rotating::open(dir.join("rmlx.log"), MAX_SIZE, KEEP)?;
    tracing_subscriber::registry()
        .with(filter)
        .with(fmt::layer().with_writer(io::stderr))
        .with(fmt::layer().with_ansi(false).with_writer(file))
        .with(Crashes)
        .try_init()?;
    Ok(level)
}

struct Crashes;

impl<S: Subscriber> Layer<S> for Crashes {
    fn on_event(&self, event: &Event<'_>, _: Context<'_, S>) {
        if *event.metadata().level() == Severity::ERROR {
            rmlx_engine::telemetry::event(event);
        }
    }
}

#[derive(Debug)]
pub struct Rotating {
    path: PathBuf,
    max: u64,
    keep: usize,
    file: Mutex<Option<(File, u64)>>,
}

impl Rotating {
    pub fn open(path: PathBuf, max: u64, keep: usize) -> io::Result<Self> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let file = append(&path)?;
        Ok(Self { path, max, keep, file: Mutex::new(Some(file)) })
    }

    fn numbered(&self, n: usize) -> PathBuf {
        let mut name = self.path.clone().into_os_string();
        name.push(format!(".{n}"));
        name.into()
    }

    fn rotate(&self, file: &mut Option<(File, u64)>) -> io::Result<()> {
        file.take();
        if !self.numbered(0).exists() {
            fs::rename(&self.path, self.numbered(0))?;
        }
        for n in (0..self.keep).rev() {
            let from = self.numbered(n);
            if from.exists() {
                fs::rename(from, self.numbered(n + 1))?;
            }
        }
        Ok(())
    }
}

fn append(path: &Path) -> io::Result<(File, u64)> {
    let file = OpenOptions::new().create(true).append(true).open(path)?;
    let len = file.metadata()?.len();
    Ok((file, len))
}

impl Write for &Rotating {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let mut file = self.file.lock().unwrap_or_else(PoisonError::into_inner);
        if file.as_ref().is_some_and(|(_, len)| *len > 0 && len + buf.len() as u64 > self.max) {
            let _ = self.rotate(&mut file);
        }
        let (out, len) = match &mut *file {
            Some(open) => open,
            None => file.insert(append(&self.path)?),
        };
        out.write_all(buf)?;
        *len += buf.len() as u64;
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl<'a> MakeWriter<'a> for Rotating {
    type Writer = &'a Self;

    fn make_writer(&'a self) -> Self::Writer {
        self
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::io::Write;

    use super::Rotating;

    #[test]
    fn the_log_rotates_at_its_size_limit_and_keeps_a_fixed_number_of_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("logs").join("rmlx.log");
        let log = Rotating::open(path.clone(), 100, 2).unwrap();
        for n in 0..12 {
            (&log).write_all(format!("line {n:02} {}\n", "x".repeat(20)).as_bytes()).unwrap();
        }
        let read = |name: &str| fs::read_to_string(dir.path().join("logs").join(name)).unwrap();
        let mut names: Vec<_> = fs::read_dir(path.parent().unwrap()).unwrap().map(|e| e.unwrap().file_name()).collect();
        names.sort();
        assert_eq!(names, ["rmlx.log", "rmlx.log.1", "rmlx.log.2"]);
        for name in ["rmlx.log", "rmlx.log.1", "rmlx.log.2"] {
            assert!(read(name).len() <= 100, "{name}");
        }
        assert!(read("rmlx.log").ends_with(&format!("line 11 {}\n", "x".repeat(20))));
        assert!(read("rmlx.log.2").starts_with("line 03"), "the oldest kept file; lines 00–02 rotated away");
    }

    #[test]
    fn a_file_left_aside_by_a_failed_rotation_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        let file = |name: &str| dir.path().join(name);
        fs::write(file("rmlx.log.0"), "zero").unwrap();
        let log = Rotating::open(file("rmlx.log"), 10, 3).unwrap();
        (&log).write_all(b"first line\n").unwrap();
        (&log).write_all(b"second\n").unwrap();
        (&log).write_all(b"third\n").unwrap();
        let read = |name: &str| fs::read_to_string(file(name)).unwrap();
        assert_eq!(read("rmlx.log"), "third\n");
        assert_eq!((read("rmlx.log.1"), read("rmlx.log.2")), ("first line\nsecond\n".into(), "zero".into()));
    }

    #[cfg(windows)]
    #[test]
    fn a_failed_rotation_keeps_every_line_and_every_rotated_file() {
        use std::os::windows::fs::OpenOptionsExt;

        let dir = tempfile::tempdir().unwrap();
        let file = |name: &str| dir.path().join(name);
        fs::write(file("rmlx.log.1"), "one").unwrap();
        fs::write(file("rmlx.log.2"), "two").unwrap();
        let log = Rotating::open(file("rmlx.log"), 100, 3).unwrap();
        let reader = fs::OpenOptions::new().read(true).share_mode(1 | 2).open(file("rmlx.log")).unwrap();
        let lines: String = (0..20).map(|n| format!("line {n:02} {}\n", "x".repeat(20))).collect();
        for line in lines.split_inclusive('\n') {
            (&log).write_all(line.as_bytes()).unwrap();
        }
        let read = |name: &str| fs::read_to_string(file(name)).unwrap();
        assert_eq!(read("rmlx.log"), lines);
        assert_eq!((read("rmlx.log.1"), read("rmlx.log.2")), ("one".into(), "two".into()));

        drop(reader);
        (&log).write_all(b"last\n").unwrap();
        assert_eq!(read("rmlx.log"), "last\n");
        assert_eq!(read("rmlx.log.1"), lines);
        assert_eq!((read("rmlx.log.2"), read("rmlx.log.3")), ("one".into(), "two".into()));
    }
}
