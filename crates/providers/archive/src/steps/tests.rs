//! Tests the join, extract and compress steps, including naming, volumes, failures and when an archive is extracted in
//! place.

use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use rmlx_testkit::Env;
use rmlx_types::{
    Accept, Archive, ArchiveFormat, CompressJob, Compressor, EngineHint, ExtractJob, Extractor, FileEntry, FileKind,
    FileSet, Leech, Provider, Secret, Seed, Source, Step, TaskCtx, TaskError, TaskOptions,
};

use super::compress::volume_size;
use super::{Compress, Extract, Join};
use crate::testing::{Gigabytes, Lock, listing, spec, view, write, zip};
use crate::{BuiltIn, failed};

#[derive(Default)]
struct Fake {
    fails: bool,
    refuses: Option<&'static str>,
    calls: Mutex<Vec<PathBuf>>,
}

impl Provider for Fake {
    fn id(&self) -> &str {
        "fake"
    }
}

#[async_trait]
impl Extractor for Fake {
    fn handles(&self, _: &FileEntry) -> Accept {
        Accept::Yes(u8::from(self.fails) + 1)
    }

    async fn extract(&self, job: &ExtractJob, _: &TaskCtx) -> Result<FileSet, TaskError> {
        self.calls.lock().unwrap().push(job.archive.path.clone());
        if let Some(key) = self.refuses {
            return Err(TaskError::failed(key, ""));
        }
        if self.fails { Err(failed("broken")) } else { Ok(FileSet::default()) }
    }
}

fn files(env: &Env, paths: &[&str]) -> FileSet {
    for path in paths {
        write(&env.folder().join(path), path.as_bytes());
    }
    paths.iter().map(|p| FileEntry::new(*p, p.len() as u64, FileKind::Other)).collect::<Vec<_>>().into()
}

fn extracting(password: Option<&str>) -> TaskOptions {
    TaskOptions { extract: Some(Archive { password: password.map(Secret::new) }), ..TaskOptions::default() }
}

#[tokio::test]
async fn a_folder_extracts_first_volumes_and_archives_then_deletes_them() {
    let env = Env::start().await.unwrap();
    let set = files(&env, &["d/a.zip", "d/b.part1.rar", "d/b.part2.rar", "d/c.txt"]);
    let (broken, fake) = (Arc::new(Fake { fails: true, ..Fake::default() }), Arc::new(Fake::default()));
    let step = Extract { extractors: vec![broken.clone(), fake.clone()], in_place: None };
    let spec = spec(extracting(None), false);
    let out = step.run(view(&spec), &env.ctx(), set).await.unwrap();
    let calls =
        |x: &Fake| x.calls.lock().unwrap().iter().map(|p| p.to_string_lossy().replace('\\', "/")).collect::<Vec<_>>();
    assert_eq!(calls(&broken), ["d/a.zip", "d/b.part1.rar"], "the failing one is tried first");
    assert_eq!(calls(&fake), ["d/a.zip", "d/b.part1.rar"], "then the next");
    assert_eq!(listing(&env.folder()), ["d/c.txt"]);
    assert_eq!(out.name().as_deref(), Some("d"));
}

#[test]
fn an_nzb_task_is_not_extracted_here_because_sabnzbd_unpacks_it() {
    let step = Extract { extractors: vec![], in_place: None };
    let mut task = spec(extracting(None), false);
    assert!(step.wanted(view(&task)));
    task.engine = EngineHint::Named("sabnzbd".into());
    assert!(!step.wanted(view(&task)), "a link to an NZB");
    task.engine = EngineHint::Auto;
    task.source = Source::NzbFile(vec![1]);
    assert!(!step.wanted(view(&task)), "an NZB file");
}

#[tokio::test]
async fn a_failed_folder_keeps_its_archives() {
    let env = Env::start().await.unwrap();
    let set = files(&env, &["d/a.zip", "d/c.txt"]);
    let step = Extract { extractors: vec![Arc::new(Fake { fails: true, ..Fake::default() })], in_place: None };
    let spec = spec(extracting(None), false);
    step.run(view(&spec), &env.ctx(), set).await.unwrap();
    assert_eq!(listing(&env.folder()), ["d/a.zip", "d/c.txt"]);
}

#[tokio::test]
async fn a_single_archive_becomes_its_base_name() {
    let env = Env::start().await.unwrap();
    zip(&env.folder().join("x.zip"), &[("in.txt", b"in"), ("junk.aria2", b"j")], Lock::ZipCrypto, "pw");
    let set = FileSet::from(vec![FileEntry::new("x.zip", 1, FileKind::Archive)]);
    let spec = spec(extracting(Some("pw")), false);
    let out = Extract { extractors: vec![Arc::new(BuiltIn)], in_place: None }
        .run(view(&spec), &env.ctx(), set)
        .await
        .unwrap();
    assert_eq!(listing(&env.folder()), ["x/in.txt"]);
    assert_eq!(out.name().as_deref(), Some("x"));
}

#[tokio::test]
async fn an_archive_is_used_up_only_when_the_disk_is_too_small_for_it_and_its_files() {
    const FULL: (&str, f64) = ("STORAGE_LIMIT", 1e9);
    const CAPPED: (&str, f64) = ("EXTRACT_LIMIT", 1e-9);
    let limit = Some("archive.limit");
    let refused = Some("archive.failed");
    let used_up = Some("archive.used_up");
    let cases = [
        ("room for both", vec![], 5, false, None, None, (1, 0), None),
        ("larger than the disk", vec![FULL], 5, false, limit, None, (0, 1), None),
        ("too large once unpacked", vec![FULL], 0, false, limit, None, (1, 1), None),
        ("over the extract limit", vec![CAPPED], 5, false, limit, None, (1, 0), limit),
        ("seeding", vec![FULL], 5, true, limit, None, (1, 0), limit),
        ("refused in place", vec![FULL], 5, false, limit, refused, (1, 1), limit),
        ("refused in place, late", vec![FULL], 0, false, limit, refused, (1, 1), limit),
        ("wrong password", vec![FULL], 5, false, limit, Some("archive.password"), (0, 1), None),
        ("stopped partway", vec![FULL], 5, false, None, used_up, (0, 1), used_up),
    ];
    for (name, settings, size, seeds, normal, in_place, calls, end) in cases {
        let env = Env::start().await.unwrap();
        write(&env.folder().join("a.zip"), &vec![1; size]);
        let set = FileSet::from(vec![FileEntry::new("a.zip", size as u64, FileKind::Archive)]);
        let normal = Arc::new(Fake { refuses: normal, ..Fake::default() });
        let tool = Arc::new(Fake { refuses: in_place, ..Fake::default() });
        let step = Extract { extractors: vec![normal.clone()], in_place: Some(tool.clone()) };
        let seed = seeds.then_some(Seed { ratio: None, minutes: None });
        let spec = spec(TaskOptions { seed, ..extracting(None) }, false);
        let ctx = TaskCtx { settings: Arc::new(Gigabytes(settings)), ..env.ctx() };
        let ended = match step.run(view(&spec), &ctx, set).await {
            Err(TaskError::Failed { key, .. }) => Some(key),
            _ => None,
        };
        assert_eq!(ended.as_deref(), end, "{name}");
        assert_eq!((normal.calls.lock().unwrap().len(), tool.calls.lock().unwrap().len()), calls, "{name}");
    }
}

#[test]
fn equal_splits_use_wzml_xs_arithmetic() {
    let (size, split) = (5 << 30, 2000 << 20);
    assert_eq!(volume_size(size, split, false), 2_097_152_000);
    assert_eq!(volume_size(size, split, true), 5_368_709_120 / 3 + 5_368_709_120 % 3);
    assert_eq!(volume_size(size, split, true), 1_789_569_708);
}

fn leech(ctx: &mut TaskCtx, split_size: u64) {
    ctx.leech = Some(Leech { split_size, max_split_size: split_size, equal_splits: false, as_doc: false });
}

fn compressing(password: Option<&str>) -> TaskOptions {
    TaskOptions { compress: Some(Archive { password: password.map(Secret::new) }), ..TaskOptions::default() }
}

#[tokio::test]
async fn compress_names_its_output_as_wzml_x_does() {
    let step = Compress { compressors: vec![Arc::new(BuiltIn)] };
    let spec = spec(compressing(None), true);

    let env = Env::start().await.unwrap();
    let mut ctx = env.ctx();
    leech(&mut ctx, 1 << 30);
    let out = step.run(view(&spec), &ctx, files(&env, &["v.mkv"])).await.unwrap();
    assert_eq!(listing(&env.folder()), ["v/v.mkv.zip"]);
    assert_eq!(out.name().as_deref(), Some("v"));

    let env = Env::start().await.unwrap();
    let out = step.run(view(&spec), &env.ctx(), files(&env, &["d/a.txt", "d/e/b.txt"])).await.unwrap();
    assert_eq!(listing(&env.folder()), ["d.zip"]);
    assert_eq!(out.name().as_deref(), Some("d.zip"));
}

#[tokio::test]
async fn a_leech_over_the_split_size_writes_volumes_that_join_back() {
    let env = Env::start().await.unwrap();
    let mut ctx = env.ctx();
    leech(&mut ctx, 100_000);
    write(&env.folder().join("d/big.bin"), &vec![3; 250_000]);
    let set = FileSet::from(vec![FileEntry::new("d/big.bin", 250_000, FileKind::Other)]);
    let packing = spec(compressing(Some("pw")), true);
    let out = Compress { compressors: vec![Arc::new(BuiltIn)] }.run(view(&packing), &ctx, set).await.unwrap();
    assert_eq!(listing(&env.folder()), ["d.zip.001", "d.zip.002", "d.zip.003"]);
    assert_eq!(out.files.len(), 3);
    let set = FileSet::from(vec![FileEntry::new("d.zip.001", 1, FileKind::Archive)]);
    let unpacking = spec(extracting(Some("pw")), true);
    let step = Extract { extractors: vec![Arc::new(BuiltIn)], in_place: None };
    fs::create_dir(env.folder().join("v")).unwrap();
    for n in 1..=3 {
        fs::rename(env.folder().join(format!("d.zip.00{n}")), env.folder().join(format!("v/d.zip.00{n}"))).unwrap();
    }
    let set = FileSet::from(vec![FileEntry { path: "v/d.zip.001".into(), ..set.files[0].clone() }]);
    step.run(view(&unpacking), &ctx, set).await.unwrap();
    assert_eq!(fs::read(env.folder().join("v/d/big.bin")).unwrap(), vec![3; 250_000]);
    assert_eq!(listing(&env.folder()), ["v/d/big.bin"]);
}

struct Plugged(Result<usize, ()>);

impl Provider for Plugged {
    fn id(&self) -> &str {
        "plugged"
    }
    fn plugin(&self) -> bool {
        true
    }
}

#[async_trait]
impl Compressor for Plugged {
    fn formats(&self) -> &[ArchiveFormat] {
        &[ArchiveFormat::TarZst, ArchiveFormat::Zip]
    }
    async fn compress(&self, job: CompressJob, ctx: &TaskCtx) -> Result<FileSet, TaskError> {
        assert!(job.files.files.iter().all(|f| ctx.folder.join(&f.path).is_file()), "{:?}", job.files);
        write(&ctx.folder.join(&job.output), b"packed");
        let made = self.0.map_err(|()| crate::failed("broken"))?;
        assert_eq!(job.files.files.len(), made.max(1), "{:?}", job.files);
        let entry = FileEntry::new(job.output, 6, FileKind::Archive);
        Ok(FileSet::from(vec![entry; made.min(1)]))
    }
}

#[tokio::test]
async fn a_compressor_plugin_packs_first_and_zip_follows_its_failure() {
    let spec = spec(compressing(None), true);
    let step = |answer| Compress { compressors: vec![Arc::new(BuiltIn), Arc::new(Plugged(answer))] };

    let env = Env::start().await.unwrap();
    step(Ok(2)).run(view(&spec), &env.ctx(), files(&env, &["d/a.txt", "d/e/b.txt"])).await.unwrap();
    assert_eq!(listing(&env.folder()), ["d.tar.zst"]);

    let env = Env::start().await.unwrap();
    let mut ctx = env.ctx();
    leech(&mut ctx, 1 << 30);
    step(Ok(1)).run(view(&spec), &ctx, files(&env, &["v.mkv"])).await.unwrap();
    assert_eq!(listing(&env.folder()), ["v/v.mkv.tar.zst"]);

    for answer in [Err(()), Ok(0)] {
        let env = Env::start().await.unwrap();
        step(answer).run(view(&spec), &env.ctx(), files(&env, &["d/a.txt"])).await.unwrap();
        assert_eq!(listing(&env.folder()), ["d.zip"], "{answer:?}");
    }
}

#[tokio::test]
async fn a_failed_compress_leaves_the_source() {
    let env = Env::start().await.unwrap();
    let step = Compress { compressors: vec![Arc::new(crate::SevenZ::at(None))] };
    let spec = spec(compressing(None), false);
    let out = step.run(view(&spec), &env.ctx(), files(&env, &["d/a.txt"])).await.unwrap();
    assert_eq!(listing(&env.folder()), ["d/a.txt"]);
    assert_eq!(out.name().as_deref(), Some("d"));
}

#[tokio::test]
async fn join_concatenates_numbered_parts() {
    let env = Env::start().await.unwrap();
    let set = files(&env, &["d/x.bin.001", "d/x.bin.002", "d/x.bin.003", "d/keep.txt"]);
    let spec = spec(TaskOptions { join: true, ..TaskOptions::default() }, false);
    Join.run(view(&spec), &env.ctx(), set).await.unwrap();
    assert_eq!(listing(&env.folder()), ["d/keep.txt", "d/x.bin"]);
    assert_eq!(fs::read(env.folder().join("d/x.bin")).unwrap(), b"d/x.bin.001d/x.bin.002d/x.bin.003");
}

#[tokio::test]
async fn broken_archives_are_kept_and_the_task_goes_on() {
    let env = Env::start().await.unwrap();
    let set = files(&env, &["d/t.zip", "d/z.zip", "d/r.rar", "d/s.7z"]);
    zip(&env.folder().join("d/t.zip"), &[("a.txt", &[5; 10_000])], Lock::None, "");
    let truncated = fs::read(env.folder().join("d/t.zip")).unwrap();
    fs::write(env.folder().join("d/t.zip"), &truncated[..truncated.len() / 2]).unwrap();
    fs::write(env.folder().join("d/z.zip"), b"").unwrap();
    fs::write(env.folder().join("d/s.7z"), b"7z\xbc\xaf\x27\x1c garbage").unwrap();
    let tool = Arc::new(crate::SevenZ::at(crate::testing::seven_zip()));
    let step = Extract { extractors: vec![Arc::new(BuiltIn), tool], in_place: None };
    let spec = spec(extracting(Some("pw")), false);
    step.run(view(&spec), &env.ctx(), set).await.unwrap();
    assert_eq!(listing(&env.folder()), ["d/r.rar", "d/s.7z", "d/t.zip", "d/z.zip"]);
}
