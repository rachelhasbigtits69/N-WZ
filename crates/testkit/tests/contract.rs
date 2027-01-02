//! Runs every suite against the passing fakes side by side, as a provider crate would.

use rmlx_testkit::*;
use rmlx_types::{
    Actor, ArchiveFormat, CompressJob, Destination, FileKind, FileSet, Invocation, MediaJob, Query, QueryMode,
    SearchKind, Secret, Source, Surface, UserId,
};

downloader_contract!(|_| FakeDownloader::default());

mod magnet {
    use super::*;

    downloader_contract!(|_| FakeDownloader::default(), |_| Source::Magnet("magnet:?xt=urn:btih:fake".into()));
}

resolver_contract!(|_| FakeResolver::default(), |_| Source::Url(Secret::new("fake://f")));

extractor_contract!(|_| FakeExtractor::default(), |env| env.file("a.zip", 64).unwrap());

compressor_contract!(|_| FakeCompressor::default(), |env| CompressJob {
    files: FileSet::from(vec![env.file("a.bin", 64).unwrap()]),
    source: "a.bin".into(),
    output: "a.tar.zst".into(),
    format: ArchiveFormat::TarZst,
    password: None,
    volume_size: None,
});

transcoder_contract!(|_| FakeTranscoder::default(), |env| {
    (MediaJob::Convert { kind: FileKind::Video, ext: "mkv".into() }, env.file("in.mp4", 64).unwrap())
});

prober_contract!(|_| FakeProber::default(), |env| env.folder().join(env.file("a.mkv", 64).unwrap().path));

thumbnailer_contract!(|_| FakeThumbnailer::default(), |env| env.folder().join(env.file("a.mkv", 64).unwrap().path));

uploader_contract!(|_| FakeUploader::default(), |env| {
    (FileSet::from(vec![env.file("a.bin", 64).unwrap()]), Destination::Rclone { path: Some("remote:x".into()) })
});

search_contract!(|_| FakeSearch::default(), |_| Query {
    text: "ubuntu".into(),
    kind: SearchKind::Nzb,
    site: None,
    limit: 3,
    mode: QueryMode::Search
});

command_contract!(|_| FakeCommand::default(), |_| Invocation {
    actor: Actor { user: UserId(1), surface: Surface::Web },
    args: "hello".into(),
    attachment: None,
});

torrent_contract!(|_| FakeTorrent::default(), |_| Source::Magnet("magnet:?xt=urn:btih:fake".into()));
