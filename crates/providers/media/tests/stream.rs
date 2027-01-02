//! Tests the `StreamProbe` over a pipe against real ffmpeg and ffprobe; skipped without them unless
//! `RMLX_REQUIRE_TOOLS=1`.

#[cfg(test)]
mod stream_probe {
    use std::collections::BTreeMap;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;

    use bytes::Bytes;
    use futures_util::{StreamExt, stream};
    use rmlx_testkit::tools;
    use rmlx_tools::process::{self, Run};
    use rmlx_tools::{Host, Registry, Roots};
    use rmlx_types::{OptionValue, Settings, StreamError};

    struct NoSettings;

    impl Settings for NoSettings {
        fn get(&self, _: &str) -> Option<OptionValue> {
            None
        }
    }

    fn tools() -> Option<(Host, PathBuf)> {
        let registry = Registry::discover(Roots::system(BTreeMap::new())).unwrap();
        let ffmpeg = tools::require("ffmpeg")?;
        tools::require("ffprobe")?;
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

    #[tokio::test]
    async fn a_mkv_probes_and_converts_over_the_pipe() {
        let Some((mut host, ffmpeg)) = tools() else { return };
        let data = tempfile::tempdir().unwrap();
        host.data = data.path().to_path_buf();
        let dir = data.path();
        std::fs::write(
            dir.join("subs.srt"),
            "1\n00:00:00,000 --> 00:00:01,000\nhello there\n\n2\n00:00:01,500 --> 00:00:02,500\ngeneral audience\n",
        )
        .unwrap();
        make(
            &ffmpeg,
            dir,
            "-f lavfi -i testsrc=duration=3:size=64x64:rate=5 -f srt -i subs.srt -c:v mpeg4 -c:s srt out.mkv",
        )
        .await;

        let probe = rmlx_provider_media::stream_probe(&host);
        let file = std::fs::read(dir.join("out.mkv")).unwrap();
        let head = Bytes::copy_from_slice(&file[..file.len().min(1 << 20)]);
        let tracks = probe.tracks(head).await.unwrap();
        assert_eq!((tracks.audio.len(), tracks.subtitle.len()), (0, 1));
        assert_eq!(tracks.subtitle[0].index, 0);

        let input = stream::iter(
            file.chunks(64 * 1024).map(|piece| Ok::<_, StreamError>(Bytes::copy_from_slice(piece))).collect::<Vec<_>>(),
        )
        .boxed();
        let mut lines = probe.subtitles(input, 0).await.unwrap();
        let mut vtt = String::new();
        while let Some(line) = lines.next().await {
            vtt.push_str(&line.unwrap());
            vtt.push('\n');
        }
        assert!(vtt.starts_with("WEBVTT"), "{vtt}");
        assert!(vtt.contains("hello there") && vtt.contains("general audience"), "{vtt}");
    }
}
