//! Tests probing and leech thumbnails against real ffmpeg and ffprobe; skipped without them unless
//! `RMLX_REQUIRE_TOOLS=1`.

#[cfg(test)]
mod probe_track {
    use std::collections::BTreeMap;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;

    use rmlx_testkit::media::{prober, thumbnailer};
    use rmlx_testkit::{Check, Env};
    use rmlx_tools::process::{self, Run};
    use rmlx_tools::{Host, Registry, Roots};
    use rmlx_types::{FileEntry, FileKind, LeechKind, OptionValue, Settings, ThumbKind, ThumbRequest};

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

    async fn fixtures(ffmpeg: &Path, dir: &Path) {
        let video =
            "-f lavfi -i testsrc=duration=8:size=320x240:rate=10 -f lavfi -i sine=duration=8 -c:v mpeg4 -c:a aac";
        make(ffmpeg, dir, &format!("{video} video.mkv")).await;
        make(ffmpeg, dir, "-f lavfi -i testsrc=size=64x64 -frames:v 1 cover.png").await;
        let song = "-f lavfi -i sine=duration=3 -i cover.png -map 0 -map 1 -c:v copy -disposition:v attached_pic";
        make(ffmpeg, dir, &format!("{song} -metadata artist=Artist -metadata title=Title song.mp3")).await;
        std::fs::write(dir.join("notes.txt"), "plain text\n").unwrap();
    }

    #[tokio::test]
    async fn kinds_match_get_document_type() {
        let Some((host, ffmpeg)) = tools() else { return };
        let env = Env::start().await.unwrap();
        fixtures(&ffmpeg, &env.folder()).await;
        let prober = rmlx_provider_media::prober(&host);
        let probe = async |name: &str| prober.probe(&env.folder().join(name)).await.unwrap();

        let video = probe("video.mkv").await;
        assert!(video.is_video() && video.is_audio() && !video.image);
        assert_eq!((video.width, video.height, video.duration.map(|d| d.as_secs())), (Some(320), Some(240), Some(8)));
        let song = probe("song.mp3").await;
        assert!(song.is_audio() && !song.is_video(), "cover art isn't video");
        assert_eq!((song.artist.as_deref(), song.title.as_deref()), (Some("Artist"), Some("Title")));
        let image = probe("cover.png").await;
        assert!(image.image && !image.is_video() && image.width == Some(64));
        let text = probe("notes.txt").await;
        assert!(!text.image && !text.is_video() && !text.is_audio());
    }

    #[tokio::test]
    async fn leech_thumbnails_follow_the_kind() {
        let Some((host, ffmpeg)) = tools() else { return };
        let env = Env::start().await.unwrap();
        fixtures(&ffmpeg, &env.folder()).await;
        let thumbs = rmlx_provider_media::thumbnailer(&host, rmlx_provider_media::prober(&host));
        let ctx = env.ctx();
        let entry = |name: &str, kind| FileEntry::new(name, 0, kind);

        let grid = ThumbRequest { layout: Some("2-2".into()), ..ThumbRequest::default() };
        let video = thumbs.leech_thumb(&entry("video.mkv", FileKind::Video), &grid, &ctx).await.unwrap();
        assert_eq!((video.kind, video.width, video.height), (LeechKind::Video, Some(640), Some(480)));
        assert!(env.folder().join(video.thumbnail.unwrap()).is_file());

        let own = ThumbRequest { user: Some("cover.png".into()), ..grid.clone() };
        let video = thumbs.leech_thumb(&entry("video.mkv", FileKind::Video), &own, &ctx).await.unwrap();
        assert_eq!(
            (video.thumbnail.as_deref(), video.width),
            (Some(Path::new("cover.png")), Some(64)),
            "the user's wins"
        );

        let doc = ThumbRequest { as_doc: true, ..ThumbRequest::default() };
        let document = thumbs.leech_thumb(&entry("video.mkv", FileKind::Video), &doc, &ctx).await.unwrap();
        assert!(document.kind == LeechKind::Document && document.thumbnail.is_some());

        let song =
            thumbs.leech_thumb(&entry("song.mp3", FileKind::Audio), &ThumbRequest::default(), &ctx).await.unwrap();
        assert_eq!((song.kind, song.performer.as_deref()), (LeechKind::Audio, Some("Artist")));
        assert!(song.thumbnail.is_some(), "the cover is the thumbnail");

        let shots = thumbs.screenshots(Path::new("video.mkv"), 4, &ctx).await.unwrap();
        let names: Vec<_> = shots.iter().map(|s| s.to_string_lossy().replace('\\', "/")).collect();
        assert_eq!(names, (0..4).map(|i| format!("video_mltbss/SS.video_{i:02}.png")).collect::<Vec<_>>());
    }

    #[tokio::test]
    async fn a_png_or_webp_becomes_a_jpeg_and_a_text_is_refused() {
        let Some((host, ffmpeg)) = tools() else { return };
        let env = Env::start().await.unwrap();
        fixtures(&ffmpeg, &env.folder()).await;
        let webp = b"RIFF\x1a\0\0\0WEBPVP8L\x0d\0\0\0\x2f\0\0\0\x10\x07\x10\x11\x11\x88\x88\xfe\x07\0";
        std::fs::write(env.folder().join("dot.webp"), webp).unwrap();
        let thumbs = rmlx_provider_media::thumbnailer(&host, rmlx_provider_media::prober(&host));
        for image in ["cover.png", "dot.webp"] {
            let made = thumbs.thumbnail(Path::new(image), ThumbKind::Image, &env.ctx()).await.unwrap();
            assert!(std::fs::read(env.folder().join(made)).unwrap().starts_with(&[0xFF, 0xD8, 0xFF]), "{image}");
        }
        assert!(thumbs.thumbnail(Path::new("notes.txt"), ThumbKind::Image, &env.ctx()).await.is_err());
    }

    #[tokio::test]
    async fn the_contract_suites_pass() -> Check {
        let Some((host, ffmpeg)) = tools() else { return Ok(()) };
        for rule in 0..2 {
            let env = Env::start().await.unwrap();
            fixtures(&ffmpeg, &env.folder()).await;
            let (probe, file) = (rmlx_provider_media::prober(&host), env.folder().join("video.mkv"));
            match rule {
                0 => prober::writes_nothing(probe.as_ref(), &env, &file).await?,
                _ => prober::a_missing_file_is_an_error(probe.as_ref(), &env, &file).await?,
            }
        }
        for rule in 0..5 {
            let env = Env::start().await.unwrap();
            fixtures(&ffmpeg, &env.folder()).await;
            let thumbs = rmlx_provider_media::thumbnailer(&host, rmlx_provider_media::prober(&host));
            let (t, file) = (thumbs.as_ref(), env.folder().join("video.mkv"));
            match rule {
                0 => thumbnailer::progress_never_goes_backwards(t, &env, &file).await,
                1 => thumbnailer::stops_within_2s_of_cancel(t, &env, &file).await,
                2 => thumbnailer::writes_only_inside_its_folder(t, &env, &file).await,
                3 => thumbnailer::at_most_the_screenshots_asked(t, &env, &file).await,
                _ => thumbnailer::an_unwritable_folder_is_an_error(t, &env, &file).await,
            }
            .map_err(|e| format!("thumbnailer rule {rule}: {e}"))?;
        }
        Ok(())
    }
}
