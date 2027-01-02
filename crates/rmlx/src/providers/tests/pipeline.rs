//! Tests of the real pipeline over generated fixtures with WZML-X flags, checking nothing is written outside the task
//! folder.

use std::collections::{BTreeMap, HashSet};
use std::path::Path;
use std::sync::Arc;

use async_trait::async_trait;
use rmlx_engine::args;
use rmlx_engine::runtime::pipeline::{Host, NoAdvisor, Pipeline};
use rmlx_testkit::Env;
use rmlx_tools::{Registry, Roots, process};
use rmlx_types::{
    FileEntry, FileKind, FileSet, Leech, OptionValue, Origin, Role, Sent, Settings, State, TaskCtx, TaskError, TaskId,
    TaskSpec, TorrentStats, UserId,
};

use super::host;

struct Quiet;

#[async_trait]
impl Host for Quiet {
    fn ctx(&self, _: TaskId) -> Option<TaskCtx> {
        None
    }
    fn role(&self, _: TaskId) -> Role {
        Role::Owner
    }
    async fn enter(&self, _: TaskId, _: State) {}
    async fn upload_slot(&self, _: TaskId) -> Result<(), TaskError> {
        Ok(())
    }
    async fn download_slot(&self, _: TaskId) -> Result<(), TaskError> {
        Ok(())
    }
    async fn downloaded(&self, _: TaskId, _: &FileSet) -> Result<(), TaskError> {
        Ok(())
    }
    async fn uploaded(&self, _: TaskId, _: &Sent) {}
    async fn seeding_stopped(&self, _: TaskId, _: TorrentStats) {}
}

struct Map(BTreeMap<&'static str, OptionValue>);

impl Settings for Map {
    fn get(&self, key: &str) -> Option<OptionValue> {
        self.0.get(key).cloned()
    }
}

#[derive(Debug)]
pub(super) struct Outcome {
    pub files: Vec<(String, u64)>,
    pub on_disk: Vec<String>,
}

fn slash(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

fn listing(dir: &Path) -> Vec<String> {
    let mut found: Vec<String> =
        rmlx_tools::files::walk(dir).unwrap().iter().map(|p| slash(p.strip_prefix(dir).unwrap())).collect();
    found.sort();
    found
}

fn system() -> Registry {
    Registry::discover(Roots::system(BTreeMap::new())).unwrap()
}

pub(super) async fn run(input: &[(&str, Vec<u8>)], flags: &str, leech: bool, equal: bool) -> Outcome {
    let env = Env::start().await.unwrap();
    let folder = env.folder();
    for (path, bytes) in input {
        write(&folder.join(path), bytes);
    }
    run_in(&env, input.iter().map(|(p, b)| (*p, b.len() as u64)).collect(), flags, leech, equal).await
}

pub(super) async fn run_in(env: &Env, input: Vec<(&str, u64)>, flags: &str, leech: bool, equal: bool) -> Outcome {
    let folder = env.folder();
    let mapped = args::parse(flags).task(leech).unwrap();
    let mut spec = TaskSpec {
        owner: UserId(1),
        origin: Origin::Api { token: 0 },
        source: rmlx_types::Source::Magnet("magnet:?xt=urn:btih:a".into()),
        engine: mapped.engine,
        opts: mapped.opts,
        dest: mapped.dest,
    };
    let settings = Map(BTreeMap::from([("EQUAL_SPLITS", OptionValue::Bool(equal))]));
    rmlx_engine::access::allowlist::ffmpeg(&mut spec, Role::Owner, &settings, &settings).unwrap();
    let built = super::super::build(&host(system()), None, &HashSet::new(), Default::default());
    let mut ctx = env.ctx();
    ctx.leech = Leech::of(&spec, &settings, rmlx_types::BOT_PART_LIMIT);
    ctx.settings = Arc::new(settings);
    ctx.media = built.media.thumbnailer;
    ctx.prober = built.media.prober;
    let set: Vec<FileEntry> = input.into_iter().map(|(p, size)| FileEntry::new(p, size, FileKind::Other)).collect();
    let pipeline = Pipeline::new(built.steps, Arc::new(NoAdvisor));
    let files = pipeline.run(&spec, &ctx, set.into(), &Quiet).await.unwrap();
    let root = folder.parent().and_then(Path::parent).unwrap();
    let outside: Vec<String> = listing(root).into_iter().filter(|p| !p.starts_with("data/task/")).collect();
    assert!(outside.is_empty(), "written outside the task folder: {outside:?}");
    let files = files.files.iter().map(|f| (slash(&files.base.join(&f.path)), f.size)).collect();
    Outcome { files, on_disk: listing(&folder) }
}

pub(super) fn write(path: &Path, bytes: &[u8]) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
}

pub(super) fn noise(n: usize) -> Vec<u8> {
    let mut x: u32 = 0x9e37_79b9;
    (0..n)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            (x >> 24) as u8 | 1
        })
        .collect()
}

pub(super) fn zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    use std::io::Write;
    let mut out = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for (name, bytes) in entries {
        out.start_file(*name, options).unwrap();
        out.write_all(bytes).unwrap();
    }
    out.finish().unwrap().into_inner()
}

pub(super) async fn video(dir: &Path, name: &str) -> Option<u64> {
    let ffmpeg = rmlx_testkit::tools::require("ffmpeg")?;
    let args = [
        "-hide_banner",
        "-loglevel",
        "error",
        "-f",
        "lavfi",
        "-i",
        "testsrc=duration=20:size=320x240:rate=10",
        "-f",
        "lavfi",
        "-i",
        "sine=duration=20",
        "-vf",
        "noise=c0s=30:c1s=30:c2s=30:allf=t",
        "-c:v",
        "mpeg4",
        "-q:v",
        "5",
        "-c:a",
        "aac",
        "-shortest",
        name,
    ];
    std::fs::create_dir_all(dir).unwrap();
    let run = process::Run { args: args.iter().map(Into::into).collect(), ..process::Run::new(ffmpeg, dir) };
    let done = process::run(run, |_| {}).await.unwrap();
    assert!(done.status.success(), "{}", done.stderr);
    Some(std::fs::metadata(dir.join(name)).unwrap().len())
}

#[tokio::test]
async fn a_broken_file_goes_through_every_step() {
    let input = [
        ("d/bad.zip", noise(4000)),
        ("d/bad.part1.rar", noise(300)),
        ("d/x.bin.001", noise(10)),
        ("d/keep.txt", b"keep".to_vec()),
    ];
    let media = if rmlx_testkit::tools::require("ffmpeg").is_some() { "-ss -sv -cv mp4" } else { "" };
    let out = run(&input, &format!("-j -e {media} -ns keep:kept -z"), false, false).await;
    assert_eq!(out.on_disk, ["d.zip"]);
    assert_eq!(out.files.iter().map(|f| f.0.as_str()).collect::<Vec<_>>(), ["d.zip"]);
}

#[tokio::test]
async fn the_media_steps_on_a_video() {
    let env = Env::start().await.unwrap();
    let Some(size) = video(&env.folder(), "v.mkv").await else { return };
    let input = vec![("v.mkv", size)];
    let out = run_in(&env, input.clone(), "-ss 4", true, false).await;
    let shots: Vec<String> = (0..4).map(|i| format!("v/v_mltbss/SS.v_{i:02}.png")).collect();
    assert_eq!(
        out.on_disk,
        [&["v/v.mkv".to_owned()], &shots[..]].concat(),
        "common.py:1104-1128, media_utils.py:261-275"
    );

    let env = Env::start().await.unwrap();
    video(&env.folder(), "v.mkv").await;
    let out = run_in(&env, input.clone(), "-sv 8:2", true, false).await;
    assert_eq!(out.on_disk, ["v/SAMPLE.v.mkv", "v/v.mkv"], "common.py:1237-1286");

    let env = Env::start().await.unwrap();
    video(&env.folder(), "v.mkv").await;
    let out = run_in(&env, input.clone(), "-cv mp4", false, false).await;
    assert_eq!(out.on_disk, ["v.mp4"], "common.py:1130-1235");

    let copy = r#"-ff ["-i mltb.mkv -c copy mltb.mkv"]"#;
    let env = Env::start().await.unwrap();
    video(&env.folder(), "v.mkv").await;
    let out = run_in(&env, input.clone(), copy, false, false).await;
    assert_eq!(out.on_disk, ["v/ffmpeg13.v.mkv", "v/v.mkv"], "common.py:968-979");

    let env = Env::start().await.unwrap();
    video(&env.folder(), "v.mkv").await;
    let out = run_in(&env, input.clone(), &copy.replace("-c copy", "-c copy -del"), false, false).await;
    assert_eq!(out.on_disk, ["v.mkv"], "common.py:991-1003");

    let env = Env::start().await.unwrap();
    video(&env.folder(), "v.mkv").await;
    let out = run_in(&env, input.clone(), "-meta title=T", false, false).await;
    assert_eq!(out.on_disk, ["v.mkv"], "metadata_utils.py:7-168: tags written in place");

    let env = Env::start().await.unwrap();
    video(&env.folder(), "v.mkv").await;
    let out = run_in(&env, input.clone(), "-ss 2 -sv 8:2 -z", false, false).await;
    assert_eq!(out.on_disk, ["v.zip"]);

    let env = Env::start().await.unwrap();
    video(&env.folder(), "v.mkv").await;
    let limit = 3_000_000 + size / 3;
    let out = run_in(&env, input, &format!("-sp {limit} -med"), true, false).await;
    assert!(out.files.len() >= 2, "{out:?}");
    for (i, (name, len)) in out.files.iter().enumerate() {
        assert_eq!(name, &format!("v.part{:03}.mkv", i + 1), "media_utils.py:828-929");
        assert!(*len <= limit, "{name}: {len} > {limit}");
    }
}
