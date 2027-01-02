//! Contract tests of the torrent provider against a local librqbit seeder, offline: selection, seeding, cleanup,
//! rounds when disk is short and what a restart leaves of them.

#![expect(clippy::unwrap_used, reason = "the fixture helpers fail the test as a #[test] would")]

use std::net::{Ipv4Addr, SocketAddr};
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use async_trait::async_trait;
use librqbit::limits::LimitsConfig;
use librqbit::{CreateTorrentOptions, ListenerOptions, Session, SessionOptions};
use rmlx_provider_torrent::Torrent;
use rmlx_testkit::{Env, downloader_contract, fixture_bytes, torrent_contract};
use rmlx_types::{
    Answer, AskError, Asker, CHANGED, DownloadJob, Downloader, FileSet, Left, Prompt, Room, Seed, SeedLimits, Source,
    TaskError, TaskId,
};

const MOVIE: usize = 1 << 20;
const THREE: [(&str, usize); 3] = [("a.txt", 10_000), ("b.txt", 20_000), ("c.txt", 30_000)];

struct Seeded {
    movie: String,
    three: String,
}

fn seeded() -> &'static Seeded {
    static SEEDED: OnceLock<Seeded> = OnceLock::new();
    SEEDED.get_or_init(|| {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let runtime = tokio::runtime::Runtime::new().unwrap();
            runtime.block_on(async move {
                let (seeded, _session) = serve().await;
                tx.send(seeded).unwrap();
                std::future::pending::<()>().await;
            });
        });
        rx.recv().unwrap()
    })
}

async fn serve() -> (Seeded, Arc<Session>) {
    let dir = fixtures();
    let options = SessionOptions {
        dht: None,
        disable_trackers: true,
        disable_local_service_discovery: true,
        listen: Some(ListenerOptions { listen_addr: (Ipv4Addr::LOCALHOST, 0).into(), ..ListenerOptions::default() }),
        ratelimits: LimitsConfig { upload_bps: NonZeroU32::new(1 << 19), download_bps: None },
        ..SessionOptions::default()
    };
    let session = Session::new_with_opts(dir.clone(), options).await.unwrap();
    let peer: SocketAddr = session.listen_addr().unwrap();
    let create = || CreateTorrentOptions { name: None, trackers: Vec::new(), piece_length: Some(1 << 16) };
    let (movie, live) = session.create_and_serve_torrent(&dir.join("movie.bin"), create()).await.unwrap();
    live.wait_until_initialized().await.unwrap();
    let (three, live) = session.create_and_serve_torrent(&dir.join("three"), create()).await.unwrap();
    live.wait_until_initialized().await.unwrap();
    let magnet = |made: librqbit::CreateTorrentResult| format!("{}&x.pe={peer}", made.as_magnet());
    (Seeded { movie: magnet(movie), three: magnet(three) }, session)
}

fn fixtures() -> PathBuf {
    let dir = std::env::temp_dir().join("rmlx-torrent-fixtures");
    std::fs::create_dir_all(dir.join("three")).unwrap();
    let write = |name: &str, n| {
        let (path, part) = (dir.join(name), dir.join(format!("{name}.{}", std::process::id())));
        if !path.exists() {
            std::fs::write(&part, fixture_bytes(n)).unwrap();
            std::fs::rename(&part, &path).unwrap();
        }
    };
    write("movie.bin", MOVIE);
    THREE.iter().for_each(|(name, n)| write(&format!("three/{name}"), *n));
    dir
}

fn torrent() -> Torrent {
    Torrent::isolated(std::env::temp_dir().join("rmlx-torrent-state"))
}

downloader_contract!(|_| torrent(), |_| Source::Magnet(seeded().movie.clone()));
torrent_contract!(|_| torrent(), |_| Source::Magnet(seeded().movie.clone()));

fn files_under(folder: &Path) -> Vec<String> {
    let mut found = Vec::new();
    let mut dirs = vec![folder.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                dirs.push(path);
            } else {
                found.push(path.strip_prefix(folder).unwrap().to_string_lossy().replace('\\', "/"));
            }
        }
    }
    found.sort();
    found
}

fn paths(files: &FileSet) -> Vec<String> {
    files.files.iter().map(|f| f.path.to_string_lossy().replace('\\', "/")).collect()
}

#[tokio::test]
async fn a_magnet_arrives_whole_with_its_name_and_engine() {
    let env = Env::start().await.unwrap();
    let ctx = env.ctx();
    let done = torrent().download(&DownloadJob::owner(Source::Magnet(seeded().movie.clone())), &ctx).await.unwrap();
    assert_eq!(paths(&done.files), ["movie.bin"]);
    assert_eq!(std::fs::read(env.folder().join("movie.bin")).unwrap(), fixture_bytes(MOVIE));
    let detail = ctx.progress.snapshot().detail;
    assert_eq!((detail.name.as_str(), detail.engine.starts_with("librqbit v")), ("movie.bin", true));
    assert!(done.seed.is_none(), "without -d the torrent leaves the session");
}

struct Pick(&'static str);

#[async_trait]
impl Asker for Pick {
    async fn ask(&self, _: TaskId, prompt: Prompt) -> Result<Answer, AskError> {
        match prompt {
            Prompt::SelectFiles(files) if files.len() == THREE.len() => {
                Ok(Answer::Selected(files.iter().position(|f| f.path.ends_with(self.0)).into_iter().collect()))
            }
            _ => Err(AskError::Timeout),
        }
    }
}

#[tokio::test]
async fn selecting_one_of_three_files_leaves_only_it() {
    let env = Env::start().await.unwrap();
    let ctx = env.ctx_asking(Arc::new(Pick("b.txt")));
    let mut job = DownloadJob::owner(Source::Magnet(seeded().three.clone()));
    job.opts.select = true;
    let done = torrent().download(&job, &ctx).await.unwrap();
    assert_eq!(paths(&done.files), ["three/b.txt"]);
    assert_eq!(files_under(&env.folder()), ["three/b.txt"]);
    assert_eq!(ctx.progress.snapshot().total, 20_000);
}

#[tokio::test]
async fn seeding_ends_at_its_time_limit_and_keeps_the_files() {
    let env = Env::start().await.unwrap();
    let ctx = env.ctx();
    let mut job = DownloadJob::owner(Source::Magnet(seeded().movie.clone()));
    job.opts.seed = Some(Seed { ratio: None, minutes: None });
    let done = torrent().download(&job, &ctx).await.unwrap();
    let limits = SeedLimits { ratio: None, time: Some(Duration::from_secs(1)) };
    let seeding = done.seed.unwrap().seed(limits, &ctx);
    tokio::time::timeout(Duration::from_secs(5), seeding).await.unwrap().unwrap();
    assert!(ctx.progress.snapshot().detail.torrent.unwrap().seeding_secs >= 1);
    assert_eq!(files_under(&env.folder()), ["movie.bin"]);
}

#[tokio::test]
async fn a_dropped_download_leaves_nothing_behind() {
    let env = Env::start().await.unwrap();
    let (ctx, torrent) = (env.ctx(), torrent());
    let job = DownloadJob::owner(Source::Magnet(seeded().movie.clone()));
    let download = torrent.download(&job, &ctx);
    let started = async {
        while ctx.progress.snapshot().done == 0 {
            tokio::time::sleep(Duration::from_millis(20)).await
        }
    };
    tokio::select! { _ = download => panic!("finished before it was dropped"), () = started => {} }
    for _ in 0..100 {
        if files_under(&env.folder()).is_empty() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("left {:?}", files_under(&env.folder()));
}

#[derive(Debug)]
struct Free(u64);

#[async_trait]
impl Room for Free {
    async fn claim(&self, take: &mut (dyn FnMut(u64) -> bool + Send)) -> Result<Option<u64>, TaskError> {
        Ok((!take(self.0)).then_some(self.0))
    }
    async fn free(&self) -> u64 {
        self.0
    }
}

async fn rounds(job: DownloadJob) -> (Vec<Vec<String>>, Option<TaskError>) {
    let env = Env::start().await.unwrap();
    let ctx = env.ctx();
    let mut rounds = Vec::new();
    let mut next = torrent().download(&job, &ctx).await;
    loop {
        let done = match next {
            Ok(done) => done,
            Err(error) => return (rounds, Some(error)),
        };
        for file in &done.files.files {
            let size = usize::try_from(file.size).unwrap();
            assert_eq!(std::fs::read(env.folder().join(&file.path)).unwrap(), fixture_bytes(size), "{file:?}");
        }
        assert_eq!(ctx.progress.snapshot().total, 60_000, "the total stays the whole torrent's");
        rounds.push(paths(&done.files));
        std::fs::remove_dir_all(env.folder()).unwrap();
        std::fs::create_dir_all(env.folder()).unwrap();
        ctx.progress.restart("");
        let Some(more) = done.more else { return (rounds, None) };
        next = more.next(&ctx).await;
    }
}

fn three(room: Option<u64>, stream: Option<u32>) -> DownloadJob {
    let mut job = DownloadJob::owner(Source::Magnet(seeded().three.clone()));
    job.room = room.map(|free| Arc::new(Free(free)) as Arc<dyn Room>);
    job.opts.stream = stream;
    job
}

#[tokio::test]
async fn a_torrent_that_fits_comes_whole_and_one_that_does_not_in_rounds() {
    let (a, b, c) = ("three/a.txt", "three/b.txt", "three/c.txt");
    assert_eq!(rounds(three(Some(60_000), None)).await, (vec![vec![a.into(), b.into(), c.into()]], None));
    let two = vec![vec![a.to_owned(), b.to_owned()], vec![c.to_owned()]];
    assert_eq!(rounds(three(Some(30_000), None)).await, (two.clone(), None));
    assert_eq!(rounds(three(None, Some(2))).await, (two, None));
    assert_eq!(rounds(three(Some(60_000), Some(1))).await.0.len(), 3);
}

#[tokio::test]
async fn a_file_no_disk_space_can_hold_fails_after_the_others() {
    let (rounds, error) = rounds(three(Some(25_000), None)).await;
    assert_eq!(rounds, [["three/a.txt"], ["three/b.txt"]]);
    let Some(TaskError::Failed { key, args, .. }) = error else { panic!("{error:?}") };
    assert_eq!((key.as_str(), args[0].1.as_str()), ("torrent.no_room", "c.txt"));
}

async fn left_after_one_round(mut job: DownloadJob) -> (Left, DownloadJob) {
    let env = Env::start().await.unwrap();
    let ctx = env.ctx_asking(Arc::new(Pick("b.txt")));
    let left = torrent().download(&job, &ctx).await.unwrap().more.unwrap().left();
    job.left = Some(left.clone());
    (left, job)
}

#[tokio::test]
async fn a_restart_takes_only_the_files_left() {
    let (b, c) = ("three/b.txt".to_owned(), "three/c.txt".to_owned());
    let (left, mut job) = left_after_one_round(three(None, Some(1))).await;
    assert_eq!((left.files.as_slice(), left.total, left.count), (&[1, 2][..], 60_000, 3));
    job.opts.select = true;
    assert_eq!(rounds(job.clone()).await, (vec![vec![b.clone()], vec![c.clone()]], None), "nobody is asked again");
    job.opts.stream = Some(u32::MAX);
    assert_eq!(rounds(job.clone()).await, (vec![vec![b, c]], None), "the rest fits now");

    let bad = [
        Left { torrent: "0".repeat(40), ..left.clone() },
        Left { files: vec![1, 7], ..left.clone() },
        Left { files: vec![1, 1], ..left.clone() },
        Left { files: Vec::new(), ..left.clone() },
        Left { total: 1, ..left.clone() },
        Left { total: u64::MAX, ..left.clone() },
        Left { count: 1, ..left.clone() },
        Left { count: usize::MAX, ..left },
    ];
    for left in bad {
        job.left = Some(left.clone());
        let (rounds, error) = rounds(job.clone()).await;
        assert!(rounds.is_empty(), "{left:?}");
        assert!(matches!(error, Some(TaskError::Failed { ref key, .. }) if key == CHANGED), "{left:?}: {error:?}");
    }
}

#[cfg(windows)]
#[tokio::test]
async fn names_windows_cannot_store_are_kept_under_safe_ones() {
    let made = std::env::temp_dir().join(format!("rmlx-torrent-odd-{}", std::process::id()));
    let odd = made.join("Movie_ Two");
    std::fs::create_dir_all(odd.join("sub_")).unwrap();
    let files = [("a_b.txt", "a:b.txt", "ab.txt"), ("one.txt", "NUL.txt", "_NUL.txt"), ("sub_/c.txt", "", "sub/c.txt")];
    let env = Env::start().await.unwrap();
    let kept = env.folder().join("Movie Two");
    std::fs::create_dir_all(kept.join("sub")).unwrap();
    for (i, (plain, _, safe)) in files.iter().enumerate() {
        std::fs::write(odd.join(plain), fixture_bytes(1000 + i)).unwrap();
        std::fs::write(kept.join(safe), fixture_bytes(1000 + i)).unwrap();
    }
    let options = CreateTorrentOptions { name: None, trackers: Vec::new(), piece_length: Some(1 << 16) };
    let spawner = librqbit::spawn_utils::BlockingSpawner::new(1);
    let mut bytes = librqbit::create_torrent(&odd, options, &spawner).await.unwrap().as_bytes().unwrap().to_vec();
    std::fs::remove_dir_all(&made).unwrap();
    for (plain, stored) in
        [("Movie_ Two", "Movie: Two"), ("a_b.txt", "a:b.txt"), ("one.txt", "NUL.txt"), ("sub_", "sub.")]
    {
        let at = bytes.windows(plain.len()).position(|w| w == plain.as_bytes()).unwrap();
        bytes[at..at + stored.len()].copy_from_slice(stored.as_bytes());
    }
    let (torrent, ctx, job) = (torrent(), env.ctx(), DownloadJob::owner(Source::TorrentFile(bytes)));
    let download = torrent.download(&job, &ctx);
    let done = tokio::time::timeout(Duration::from_secs(20), download).await.expect("no byte is missing").unwrap();
    let mut found = paths(&done.files);
    found.sort();
    assert_eq!(found, ["Movie Two/_NUL.txt", "Movie Two/ab.txt", "Movie Two/sub/c.txt"]);
    assert_eq!(files_under(&env.folder()), found);
}
