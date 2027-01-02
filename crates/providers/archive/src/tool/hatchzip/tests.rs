//! Tests HatchZip's arguments, listing check and progress lines; the ignored one runs the real program, found on `PATH`
//! or named by `RMLX_HATCHZIP`, through the extract step on a disk made to look full.

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use rmlx_testkit::Env;
use rmlx_tools::process::{self, Run};
use rmlx_types::{
    Archive, ArchiveFormat, CompressJob, Compressor, ExtractJob, Extractor, FileEntry, FileKind, FileSet, OptionValue,
    Secret, Settings, Step, TaskCtx, TaskError, TaskOptions,
};

use super::{HatchZip, Watch, args, judge};
use crate::steps::Extract;
use crate::testing::{Lock, listing, seven_zip, spec, view, write, zip};
use crate::{BuiltIn, SevenZ};

fn key<T: std::fmt::Debug>(result: Result<T, TaskError>) -> String {
    match result {
        Err(TaskError::Failed { key, .. }) => key,
        other => format!("{other:?}"),
    }
}

#[test]
fn the_archive_is_checked_first_and_the_reserve_is_kept() {
    let args = args("/t/a.zip".into(), "/t/a".into(), "5".into());
    let args: Vec<_> = args.iter().map(|a| a.to_string_lossy()).collect();
    assert_eq!(
        args.join(" "),
        "extract /t/a.zip -o /t/a --yes --progress-json --verify-first --keep-both --no-checksum-file --keep-free 5"
    );
}

#[test]
fn a_listing_is_judged_before_anything_is_freed() {
    let listing = |state: &str, entry: &str| {
        format!(
            r#"{{"version":1,"archives":[{{"state":"{state}","entries":[{{"path":"d","kind":"directory","size_bytes":0}},{entry}],"error":null}}]}}"#
        )
    };
    let file = r#"{"path":"d/a","kind":"file","size_bytes":10}"#;
    assert_eq!(judge(&listing("fresh", file), Some(10)), Ok(()));
    assert_eq!(key(judge(&listing("fresh", file), Some(9))), "archive.limit");
    for (state, entry, refused) in [
        ("resuming", file, "archive.failed"),
        ("fresh", r#"{"path":"l","kind":"symlink","size_bytes":1}"#, "archive.unsafe"),
        ("fresh", r#"{"path":"l","kind":"hard_link","size_bytes":1}"#, "archive.unsafe"),
        ("fresh", r#"{"path":"../a","kind":"file","size_bytes":1}"#, "archive.unsafe"),
        ("fresh", r#"{"path":"a","kind":"file","size_bytes":null}"#, "archive.failed"),
    ] {
        assert_eq!(key(judge(&listing(state, entry), None)), refused, "{entry}");
    }
    assert_eq!(key(judge("", None)), "archive.failed");
}

#[test]
fn recorded_lines_give_the_archives_bytes_and_say_when_it_is_used_up() {
    let mut watch = Watch { size: 1000, ..Watch::default() };
    let mut line = |text: &str| (watch.line(text), watch.used_up);
    assert_eq!(line(r#"{"schema":1,"event":"planned","total_bytes":200,"fits":true}"#), (0, false));
    assert_eq!(line(r#"{"schema":1,"event":"checking","what":"verify"}"#), (0, false));
    assert_eq!(line(r#"{"schema":1,"event":"extracting","bytes_done":0,"total_bytes":200}"#), (0, true));
    assert_eq!(line(r#"{"schema":1,"event":"extracting","bytes_done":50,"total_bytes":200}"#), (250, true));
    assert_eq!(line(r#"{"schema":1,"event":"extracting","bytes_done":40,"total_bytes":200}"#), (0, true));
    assert_eq!(line(r#"{"schema":1,"event":"extracting","bytes_done":900,"total_bytes":200}"#), (750, true));
    assert_eq!(line(r#"{"schema":1,"event":"error","progress_saved":true}"#), (0, true));
    assert_eq!(line(r#"{"schema":1,"event":"error","progress_saved":false}"#), (0, false));
    assert_eq!(line("not json"), (0, false));
}

struct Tight(PathBuf);

impl Settings for Tight {
    fn get(&self, key: &str) -> Option<OptionValue> {
        let free = rmlx_tools::files::free_space(&self.0).filter(|_| key == "STORAGE_LIMIT")?;
        Some(OptionValue::Float((free - ROOM) as f64 / f64::from(1 << 30)))
    }
}

struct Real {
    step: Extract,
    env: Env,
}

const FILES: usize = 80;
const ROOM: u64 = 250 << 20;

impl Real {
    async fn start(program: &Path) -> Self {
        let tool: Arc<dyn Extractor> = Arc::new(HatchZip(program.to_owned()));
        let extractors: Vec<Arc<dyn Extractor>> = vec![Arc::new(BuiltIn), Arc::new(SevenZ::at(seven_zip()))];
        Self { step: Extract { extractors, in_place: Some(tool) }, env: Env::start().await.unwrap() }
    }

    fn at(&self, name: &str) -> PathBuf {
        self.env.folder().join(name)
    }

    fn ctx(&self) -> TaskCtx {
        TaskCtx { settings: Arc::new(Tight(self.env.folder())), ..self.env.ctx() }
    }

    async fn run(&self, name: &str, password: Option<&str>, ctx: &TaskCtx) -> Result<FileSet, TaskError> {
        let set = FileSet::from(vec![FileEntry::new(name, 1, FileKind::Archive)]);
        let extract = Some(Archive { password: password.map(Secret::new) });
        let spec = spec(TaskOptions { extract, ..TaskOptions::default() }, false);
        self.step.run(view(&spec), ctx, set).await
    }
}

fn parts() -> Vec<(String, Vec<u8>)> {
    let mut seed = 1u64;
    let mut noise = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed.to_le_bytes()
    };
    let block: Vec<u8> = (0..1 << 19).flat_map(|_| noise()).collect();
    let part = |n: usize| [&block[n * 1000..], &block[..n * 1000]].concat();
    (0..FILES).map(|n| (format!("d/{n}.bin"), part(n))).collect()
}

#[tokio::test]
#[ignore = "needs the hatchzip program and 2 GB of disk"]
async fn the_real_program_extracts_in_place_and_never_loses_an_archive_silently() {
    let program = std::env::var_os("RMLX_HATCHZIP").map(PathBuf::from);
    let program = program.or_else(|| rmlx_testkit::tools::require("hatchzip")).unwrap();
    let parts = parts();
    let entries: Vec<(&str, &[u8])> = parts.iter().map(|(n, b)| (n.as_str(), b.as_slice())).collect();
    let whole = |real: &Real, name: &str| {
        let mut left = listing(&real.env.folder());
        left.retain(|n| !n.starts_with(name));
        assert!(left.is_empty(), "{left:?}");
        let root = if real.at(name).join("d").is_dir() { real.at(name) } else { real.at(name).join("src") };
        for (path, bytes) in &parts {
            assert!(
                fs::read(root.join(path)).is_ok_and(|read| read == *bytes),
                "{path}: {:?}",
                listing(&real.env.folder())
            );
        }
    };

    let real = Real::start(&program).await;
    zip(&real.at("a.zip"), &entries, Lock::None, "");
    let ctx = real.ctx();
    let out = real.run("a.zip", Some("not needed"), &ctx).await.unwrap();
    assert_eq!((out.name().as_deref(), out.files.len()), (Some("a"), FILES));
    assert!(ctx.progress.snapshot().detail.engine.starts_with("HatchZip v"));
    assert_eq!(ctx.progress.snapshot().done, ctx.progress.snapshot().total);
    whole(&real, "a");

    let real = Real::start(&program).await;
    zip(&real.at("p.zip"), &entries, Lock::Aes, "pw");
    let size = fs::metadata(real.at("p.zip")).unwrap().len();
    for wrong in [Some("no"), None] {
        let out = real.run("p.zip", wrong, &real.ctx()).await.unwrap();
        assert_eq!(out.name().as_deref(), Some("p.zip"), "kept, and the task goes on");
        assert_eq!(listing(&real.env.folder()), ["p.zip"]);
        assert_eq!(fs::metadata(real.at("p.zip")).unwrap().len(), size);
    }
    real.run("p.zip", Some("pw"), &real.ctx()).await.unwrap();
    whole(&real, "p");

    if let Some(seven) = seven_zip() {
        let real = Real::start(&program).await;
        for (path, bytes) in &parts {
            write(&real.at("src").join(path), bytes);
        }
        let args = ["a", "-bso0", "-mx=1", "-ms=off", "s.7z", "src"].map(Into::into).to_vec();
        let made = process::run(Run { args, ..Run::new(seven, real.env.folder()) }, |_| ()).await.unwrap();
        assert!(made.status.success());
        let job = CompressJob {
            files: FileSet::default(),
            source: "src".into(),
            output: "v.zip".into(),
            format: ArchiveFormat::Zip,
            password: Some(Secret::new("pw")),
            volume_size: Some(100 << 20),
        };
        assert!(SevenZ::at(seven_zip()).compress(job, &real.env.ctx()).await.unwrap().files.len() > 3);
        fs::remove_dir_all(real.at("src")).unwrap();
        let split = Real::start(&program).await;
        fs::create_dir(split.at("v")).unwrap();
        for part in listing(&real.env.folder()).into_iter().filter(|n| n.starts_with("v.zip")) {
            fs::rename(real.at(&part), split.at("v").join(&part)).unwrap();
        }
        real.run("s.7z", None, &real.ctx()).await.unwrap();
        whole(&real, "s");
        split.run("v/v.zip.001", Some("pw"), &split.ctx()).await.unwrap();
        whole(&split, "v");
    }

    let real = Real::start(&program).await;
    zip(&real.at("a.zip"), &entries, Lock::None, "");
    let good = fs::read(real.at("a.zip")).unwrap();
    let mut bad = good.clone();
    let middle = bad.len() / 2;
    bad[middle] ^= 0xff;
    fs::write(real.at("a.zip"), &bad).unwrap();
    let job = |name: &str, limit| ExtractJob {
        archive: FileEntry::new(name, 0, FileKind::Archive),
        into: "a".into(),
        password: None,
        limit,
    };
    let tool = HatchZip(program.clone());
    assert_eq!(key(tool.extract(&job("a.zip", None), &real.ctx()).await), "archive.damaged");
    assert!(fs::read(real.at("a.zip")).unwrap() == bad);
    fs::write(real.at("a.zip"), &good).unwrap();
    assert_eq!(key(tool.extract(&job("a.zip", Some(1000)), &real.ctx()).await), "archive.limit");
    fs::hard_link(real.at("a.zip"), real.at("seeded")).unwrap();
    assert_eq!(key(real.run("a.zip", None, &real.ctx()).await), "archive.limit", "hard linked");
    assert!(fs::read(real.at("seeded")).unwrap() == good);
    fs::remove_file(real.at("seeded")).unwrap();
    let mut evil = tar::Builder::new(File::create(real.at("evil.tar")).unwrap());
    let mut link = tar::Header::new_gnu();
    link.set_entry_type(tar::EntryType::Symlink);
    link.set_size(0);
    evil.append_link(&mut link, "l", "/etc/passwd").unwrap();
    evil.into_inner().unwrap().flush().unwrap();
    assert_eq!(key(tool.extract(&job("evil.tar", None), &real.ctx()).await), "archive.unsafe");
    zip(&real.at("up.zip"), &[("../x", b"x")], Lock::None, "");
    assert_eq!(key(tool.extract(&job("up.zip", None), &real.ctx()).await), "archive.failed");
    assert_eq!(listing(&real.env.folder()), ["a.zip", "evil.tar", "up.zip"], "all refused, nothing touched");

    for cancel in [true, false] {
        fs::write(real.at("a.zip"), &good).unwrap();
        let ctx = real.ctx();
        let stop = async {
            while ctx.progress.snapshot().done == 0 {
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
            if cancel {
                ctx.cancel.cancel();
            } else {
                fs::create_dir(real.at("a/d/0.bin")).unwrap();
            }
        };
        let (stopped, ()) = tokio::join!(real.run("a.zip", None, &ctx), stop);
        if cancel {
            assert_eq!(stopped, Err(TaskError::Cancelled));
        } else {
            assert_eq!(key(stopped), "archive.used_up", "the last file had no place left");
        }
        assert!(listing(&real.env.folder()).contains(&"a.zip.hatchzip".to_owned()));
        let left = fs::metadata(real.at("a.zip")).unwrap().len();
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert_eq!(fs::metadata(real.at("a.zip")).unwrap().len(), left, "nothing still runs");
        fs::remove_dir_all(real.env.folder()).unwrap();
        fs::create_dir_all(real.env.folder()).unwrap();
    }
}
