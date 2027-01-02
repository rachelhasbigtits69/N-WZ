//! Tests the transcode steps against real ffmpeg on generated fixtures; skipped without it unless
//! `RMLX_REQUIRE_TOOLS=1`.

#[cfg(test)]
mod transcode_track {
    use std::collections::BTreeMap;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;

    use rmlx_testkit::media::transcoder;
    use rmlx_testkit::{Check, Env};
    use rmlx_tools::process::{self, Run};
    use rmlx_tools::{Host, Registry, Roots};
    use rmlx_types::{
        Destination, EngineHint, Ffmpeg, FileEntry, FileKind, FileSet, Leech, MediaJob, OptionValue, Origin, Settings,
        Source, StepId, TaskOptions, TaskSpec, TaskView, UserId,
    };

    struct NoSettings;

    impl Settings for NoSettings {
        fn get(&self, _: &str) -> Option<OptionValue> {
            None
        }
    }

    fn tools() -> Option<(Host, PathBuf)> {
        let registry = Registry::discover(Roots::system(BTreeMap::new())).unwrap();
        let ffmpeg = rmlx_testkit::tools::require("ffmpeg")?;
        rmlx_testkit::tools::require("ffprobe")?;
        let host = Host {
            tools: Arc::new(registry),
            data: PathBuf::new(),
            settings: Arc::new(NoSettings),
            daemon: Arc::new(|_| unreachable!("media runs no daemon")),
        };
        Some((host, ffmpeg))
    }

    async fn make(ffmpeg: &Path, dir: &Path, args: &str) {
        let mut argv: Vec<_> = ["-hide_banner", "-loglevel", "error", "-y"].map(Into::into).into();
        argv.extend(args.split_whitespace().map(Into::into));
        let done = process::run(Run { args: argv, ..Run::new(ffmpeg, dir) }, |_| {}).await.unwrap();
        assert!(done.status.success(), "{args}: {}", done.stderr);
    }

    async fn clip(ffmpeg: &Path, dir: &Path) -> FileEntry {
        let sources = "-f lavfi -i testsrc=duration=20:size=160x120:rate=10 -f lavfi -i sine=duration=20";
        make(ffmpeg, dir, &format!("{sources} -c:v mpeg4 -c:a aac -metadata:s:a:0 language=eng clip.mkv")).await;
        FileEntry::new("clip.mkv", std::fs::metadata(dir.join("clip.mkv")).unwrap().len(), FileKind::Video)
    }

    async fn big(ffmpeg: &Path, dir: &Path) -> FileEntry {
        let sources = "-f lavfi -i testsrc2=duration=30:size=640x360:rate=25 -f lavfi -i sine=duration=30";
        make(ffmpeg, dir, &format!("{sources} -c:v mpeg4 -b:v 3M -g 25 -c:a aac big.mkv")).await;
        FileEntry::new("big.mkv", std::fs::metadata(dir.join("big.mkv")).unwrap().len(), FileKind::Video)
    }

    const MB: u64 = 1_000_000;

    fn split_job(file: &FileEntry) -> MediaJob {
        let part_size = file.size / 3 + 3 * MB;
        MediaJob::VideoSplit { part_size, max_size: part_size }
    }

    fn names(files: &FileSet) -> Vec<String> {
        files.files.iter().map(|f| f.path.to_string_lossy().replace('\\', "/")).collect()
    }

    #[tokio::test]
    async fn each_job_runs_on_real_files() {
        let Some((host, ffmpeg)) = tools() else { return };
        let env = Env::start().await.unwrap();
        let (folder, ctx) = (env.folder(), env.ctx());
        let prober = rmlx_provider_media::prober(&host);
        let t = rmlx_provider_media::transcoder(&host, Arc::clone(&prober));
        let file = clip(&ffmpeg, &folder).await;

        let meta = MediaJob::Metadata {
            video: None,
            audio: Some("title={audiolang}".into()),
            subtitle: None,
            global: Some("title={basename}|artist=A".into()),
        };
        assert_eq!(names(&t.run(&meta, &file, &ctx).await.unwrap()), ["clip.mkv"]);
        let info = prober.probe(&folder.join("clip.mkv")).await.unwrap();
        assert_eq!((info.title.as_deref(), info.artist.as_deref()), (Some("clip"), Some("A")));

        let sample = MediaJob::Sample { seconds: 12, part: 2 };
        assert_eq!(names(&t.run(&sample, &file, &ctx).await.unwrap()), ["SAMPLE.clip.mkv"]);
        let secs = prober.probe(&folder.join("SAMPLE.clip.mkv")).await.unwrap().duration.unwrap().as_secs();
        assert!((11..=13).contains(&secs), "a 12 s sample is {secs} s");

        let argv = ["-i", "mltb.video", "-map", "0:a", "-c", "copy", "mltb.mka"].map(String::from).into();
        let custom = MediaJob::Custom { argv, delete_input: false };
        assert_eq!(names(&t.run(&custom, &file, &ctx).await.unwrap()), ["clip.mka"]);

        let convert = MediaJob::Convert { kind: FileKind::Video, ext: "mp4".into() };
        assert_eq!(names(&t.run(&convert, &file, &ctx).await.unwrap()), ["clip.mp4"]);
        assert!(!folder.join("clip.mkv").exists(), "the original goes");
        let song = FileEntry::new("clip.mka", 0, FileKind::Audio);
        let mp3 = MediaJob::Convert { kind: FileKind::Audio, ext: "mp3".into() };
        assert_eq!(names(&t.run(&mp3, &song, &ctx).await.unwrap()), ["clip.mp3"]);

        let big = big(&ffmpeg, &folder).await;
        let job = split_job(&big);
        let MediaJob::VideoSplit { max_size, .. } = job else { unreachable!() };
        let parts = t.run(&job, &big, &ctx).await.unwrap();
        assert!(parts.files.len() >= 2, "{:?}", names(&parts));
        assert_eq!(names(&parts)[0], "big.part001.mkv");
        for part in &parts.files {
            assert!(part.size <= max_size, "{} is {} bytes", part.path.display(), part.size);
            assert!(prober.probe(&folder.join(&part.path)).await.unwrap().is_video());
        }
    }

    async fn packets(ffmpeg: &Path, dir: &Path, file: &Path) -> BTreeMap<String, Vec<String>> {
        let mut streams = BTreeMap::<_, Vec<_>>::new();
        let args = "-hide_banner -loglevel error -i FILE -map 0 -map -0:t? -c copy -f framemd5 -";
        let args = args.split_whitespace().map(|a| if a == "FILE" { file.into() } else { a.into() }).collect();
        let done = process::run(Run { args, ..Run::new(ffmpeg, dir) }, |line| {
            let cols: Vec<_> = line.split(',').map(str::trim).collect();
            if let ([stream, _, _, _, size, hash, ..], false) = (cols.as_slice(), line.starts_with('#')) {
                streams.entry((*stream).to_owned()).or_default().push(format!("{size} {hash}"));
            }
        });
        let done = done.await.unwrap();
        assert!(done.status.success(), "{}: {}", file.display(), done.stderr);
        streams
    }

    #[tokio::test]
    async fn split_parts_hold_every_packet_once_and_start_on_a_keyframe() {
        let Some((host, ffmpeg)) = tools() else { return };
        let env = Env::start().await.unwrap();
        let (folder, ctx) = (env.folder(), env.ctx());
        let t = rmlx_provider_media::transcoder(&host, rmlx_provider_media::prober(&host));
        let video = "-f lavfi -i testsrc2=duration=60:size=640x360:rate=25";
        let audio = "-f lavfi -i sine=duration=60";
        std::fs::write(
            folder.join("s.srt"),
            "1\n00:00:01,000 --> 00:00:03,000\na\n\n2\n00:00:41,000 --> 00:00:43,000\nb\n",
        )
        .unwrap();
        let rate = "-b:v 3M -minrate 3M -maxrate 3M -bufsize 3M";
        let cases = [
            (
                "two 100%.mkv",
                format!("{video} {audio} {audio} -i s.srt -map 0 -map 1 -map 2 -map 3 -c:v mpeg4 {rate} -g 100"),
            ),
            ("late.ts", format!("{video} {audio} -c:v mpeg2video {rate} -g 100 -output_ts_offset 1000")),
            ("bframes.avi", format!("{video} {audio} -c:v mpeg4 {rate} -g 100 -bf 2")),
            ("sparse.mp4", format!("{video} {audio} -c:v mpeg2video {rate} -g 500 -sc_threshold 1000000000")),
        ];
        for (name, args) in cases {
            make(&ffmpeg, &folder, &format!("{args} made.{}", name.rsplit('.').next().unwrap())).await;
            std::fs::rename(folder.join("made").with_extension(name.rsplit('.').next().unwrap()), folder.join(name))
                .unwrap();
            let size = std::fs::metadata(folder.join(name)).unwrap().len();
            let limit = 10 * MB;
            let job = MediaJob::VideoSplit { part_size: limit, max_size: limit };
            let made = t.run(&job, &FileEntry::new(name, size, FileKind::Video), &ctx).await.unwrap();
            let mut joined = BTreeMap::<String, Vec<String>>::new();
            for part in &made.files {
                assert!(
                    part.size <= limit / 100 * 92,
                    "{} is {} bytes, over its budget",
                    part.path.display(),
                    part.size
                );
                for (stream, mut found) in packets(&ffmpeg, &folder, &part.path).await {
                    joined.entry(stream).or_default().append(&mut found);
                }
            }
            let source = packets(&ffmpeg, &folder, Path::new(name)).await;
            let counts = |all: &BTreeMap<String, Vec<String>>| all.values().map(Vec::len).collect::<Vec<_>>();
            assert_eq!(counts(&joined), counts(&source), "{name} in {} parts", made.files.len());
            assert!(joined == source, "{name}: the joined packets differ");
            assert!((3..=4).contains(&made.files.len()), "{name}: {:?}", names(&made));
        }
    }

    #[tokio::test]
    async fn a_split_never_touches_a_file_that_has_a_part_name() {
        let Some((host, ffmpeg)) = tools() else { return };
        let env = Env::start().await.unwrap();
        let file = big(&ffmpeg, &env.folder()).await;
        let other = env.folder().join("big.part002.mkv");
        std::fs::write(&other, "another file").unwrap();
        let t = rmlx_provider_media::transcoder(&host, rmlx_provider_media::prober(&host));
        assert!(t.run(&split_job(&file), &file, &env.ctx()).await.is_err());
        assert_eq!(std::fs::read_to_string(&other).unwrap(), "another file");
        assert!(!env.folder().join("big.part001.mkv").exists());
    }

    #[tokio::test]
    async fn an_ff_output_that_exists_keeps_the_input_and_the_output() {
        let Some((host, ffmpeg)) = tools() else { return };
        let env = Env::start().await.unwrap();
        let ctx = env.ctx();
        let t = rmlx_provider_media::transcoder(&host, rmlx_provider_media::prober(&host));
        let file = clip(&ffmpeg, &env.folder()).await;
        let output = env.folder().join(file.path.with_extension("mp4"));
        std::fs::write(&output, "another file").unwrap();
        let argv = ["-i", "mltb.mkv", "-c", "copy", "mltb.mp4"].map(String::from).to_vec();
        let job = MediaJob::Custom { argv, delete_input: true };
        assert!(t.run(&job, &file, &ctx).await.is_err());
        assert!(env.folder().join(&file.path).is_file());
        assert_eq!(std::fs::read_to_string(&output).unwrap(), "another file");
    }

    #[tokio::test]
    async fn a_single_file_through_ff_del_keeps_its_place_and_name() {
        let Some((host, ffmpeg)) = tools() else { return };
        let env = Env::start().await.unwrap();
        let mut ctx = env.ctx();
        let prober = rmlx_provider_media::prober(&host);
        let thumbs = rmlx_provider_media::thumbnailer(&host, Arc::clone(&prober));
        let t = rmlx_provider_media::transcoder(&host, Arc::clone(&prober));
        let steps = rmlx_provider_media::steps(&prober, &thumbs, &t);
        let step = |id| steps.iter().find(|s| s.id() == id).unwrap();
        let file = clip(&ffmpeg, &env.folder()).await;
        let command = ["-i", "mltb.mkv", "-map", "0", "-c", "copy", "mltb.mkv", "-del"].map(String::from).to_vec();
        let spec = TaskSpec {
            owner: UserId(1),
            origin: Origin::Api { token: 1 },
            source: Source::Magnet("m".into()),
            engine: EngineHint::Auto,
            opts: TaskOptions { ffmpeg: Some(Ffmpeg::Resolved(vec![command])), ..TaskOptions::default() },
            dest: Destination::leech(),
        };
        let task = TaskView { spec: &spec, settings: &NoSettings };
        let files = step(StepId::FfmpegCustom).run(task, &ctx, FileSet::from(vec![file])).await.unwrap();
        assert_eq!(names(&files), ["clip.mkv"], "ffmpeg15.clip.mkv loses its prefix and moves back up");
        assert!(!env.folder().join("clip").exists());

        ctx.leech = Some(Leech { split_size: 100_000, max_split_size: 4 * MB, equal_splits: false, as_doc: true });
        let parts = step(StepId::Split).run(task, &ctx, files).await.unwrap();
        assert_eq!(names(&parts)[..2], ["clip.mkv.001", "clip.mkv.002"]);
        assert!(parts.files.iter().all(|p| p.part.is_some() && !env.folder().join(&p.path).exists()));
    }

    #[tokio::test]
    async fn the_contract_suite_passes() -> Check {
        let Some((host, ffmpeg)) = tools() else { return Ok(()) };
        for rule in 0..4 {
            let env = Env::start().await.unwrap();
            let file = big(&ffmpeg, &env.folder()).await;
            let t = rmlx_provider_media::transcoder(&host, rmlx_provider_media::prober(&host));
            let job = (split_job(&file), file);
            match rule {
                0 => transcoder::progress_never_goes_backwards(t.as_ref(), &env, &job).await,
                1 => transcoder::stops_within_2s_of_cancel(t.as_ref(), &env, &job).await,
                2 => transcoder::writes_only_inside_its_folder(t.as_ref(), &env, &job).await,
                _ => transcoder::an_unwritable_folder_is_an_error(t.as_ref(), &env, &job).await,
            }
            .map_err(|e| format!("transcoder rule {rule}: {e}"))?;
        }
        Ok(())
    }
}
