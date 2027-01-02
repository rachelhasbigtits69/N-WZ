//! Tests `Range` parsing and the stream answers over fake streamers, including errors and dropped bodies.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use async_trait::async_trait;
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, header};
use axum::response::Response;
use bytes::Bytes;
use futures_util::StreamExt as _;
use http_body_util::BodyExt as _;
use rmlx_testkit::FakeStreamer;
use rmlx_types::{ByteStream, MsgRef, Profile, StreamError, StreamMedia, Streamer};

use super::range::{Range, parse_range};
use super::serve::{Kind, Target, serve};

const NOW: u64 = 1_000_000;
const MSG: MsgRef = MsgRef { chat: -5, message: 7 };
const OTHER: MsgRef = MsgRef { chat: -5, message: 9 };

fn head(entries: &[(&str, &str)]) -> HeaderMap {
    entries
        .iter()
        .map(|(name, value)| {
            (HeaderName::from_bytes(name.as_bytes()).expect("name"), HeaderValue::from_str(value).expect("value"))
        })
        .collect()
}

async fn answer(streamer: &dyn Streamer, kind: Kind, method: Method, headers: &[(&str, &str)]) -> Response {
    serve(streamer, Target { message: MSG, expires: 0 }, NOW, kind, &method, &head(headers)).await
}

async fn body(response: Response) -> Vec<u8> {
    response.into_body().collect().await.expect("body").to_bytes().to_vec()
}

fn file(len: usize) -> Bytes {
    (0..len).map(|i| (i % 251) as u8).collect()
}

#[test]
fn the_range_table() {
    let cases: &[(Option<&str>, u64, Range)] = &[
        (None, 100, Range::Full),
        (Some(""), 100, Range::Full),
        (Some("  "), 100, Range::Full),
        (Some("items=0-9"), 100, Range::Full),
        (Some("BYTES=0-9"), 100, Range::Part(0, 9)),
        (Some("bytes=abc"), 100, Range::Unsatisfiable),
        (Some("bytes=-"), 100, Range::Unsatisfiable),
        (Some("bytes=5-x"), 100, Range::Unsatisfiable),
        (Some("bytes=--5"), 100, Range::Unsatisfiable),
        (Some("bytes=1-2-3"), 100, Range::Unsatisfiable),
        (Some("bytes=0-9,20-29"), 100, Range::Part(0, 9)),
        (Some("bytes=-10"), 100, Range::Part(90, 99)),
        (Some("bytes=-0"), 100, Range::Unsatisfiable),
        (Some("bytes=-150"), 100, Range::Part(0, 99)),
        (Some("bytes=100-"), 100, Range::Unsatisfiable),
        (Some("bytes=0-1000"), 100, Range::Part(0, 99)),
        (Some("bytes=50-10"), 100, Range::Unsatisfiable),
        (Some("bytes=0-9"), 0, Range::Unsatisfiable),
        (Some("bytes=-5"), 0, Range::Unsatisfiable),
        (None, 0, Range::Full),
        (Some("bytes=0-99999999999999999999999"), 100, Range::Part(0, 99)),
        (Some("bytes=-99999999999999999999999"), 100, Range::Part(0, 99)),
        (Some("bytes=99999999999999999999999-"), 100, Range::Unsatisfiable),
        (Some("bytes=5"), 100, Range::Part(5, 99)),
    ];
    for (header, size, want) in cases {
        assert_eq!(parse_range(*header, *size), *want, "header {header:?}");
    }
}

#[tokio::test]
async fn a_byte_range_answers_206_with_exactly_its_bytes() {
    let bytes = file(300);
    let streamer: Arc<dyn Streamer> =
        Arc::new(FakeStreamer::new().with(MSG, "movie.mkv", "video/x-matroska", bytes.clone()));
    let response = answer(&*streamer, Kind::Play, Method::GET, &[("range", "bytes=0-99")]).await;
    assert_eq!(response.status(), 206);
    assert_eq!(response.headers()[header::CONTENT_RANGE], "bytes 0-99/300");
    assert_eq!(response.headers()[header::CONTENT_LENGTH], "100");
    assert_eq!(body(response).await, &bytes[..100]);
}

#[tokio::test]
async fn a_suffix_range_answers_the_last_bytes() {
    let bytes = file(300);
    let streamer: Arc<dyn Streamer> =
        Arc::new(FakeStreamer::new().with(MSG, "movie.mkv", "video/x-matroska", bytes.clone()));
    let response = answer(&*streamer, Kind::Play, Method::GET, &[("range", "bytes=-10")]).await;
    assert_eq!(response.status(), 206);
    assert_eq!(response.headers()[header::CONTENT_RANGE], "bytes 290-299/300");
    assert_eq!(body(response).await, &bytes[290..]);
}

#[tokio::test]
async fn a_start_past_the_end_is_rejected_with_416() {
    let streamer: Arc<dyn Streamer> = Arc::new(FakeStreamer::new().with(MSG, "movie.mkv", "video/mp4", file(100)));
    let response = answer(&*streamer, Kind::Play, Method::GET, &[("range", "bytes=100-")]).await;
    assert_eq!(response.status(), 416);
    assert_eq!(response.headers()[header::CONTENT_RANGE], "bytes */100");
    assert_eq!(response.headers()[header::ACCEPT_RANGES], "bytes");
    assert!(body(response).await.is_empty());
}

#[tokio::test]
async fn only_media_plays_inline_and_every_answer_is_sandboxed() {
    let html: Arc<dyn Streamer> = Arc::new(FakeStreamer::new().with(MSG, "page.html", "text/html", "<html>hi</html>"));
    let response = answer(&*html, Kind::Play, Method::GET, &[]).await;
    assert_eq!(response.status(), 200);
    assert_eq!(response.headers()[header::CONTENT_DISPOSITION], "attachment; filename*=UTF-8''page.html");
    assert_eq!(response.headers()[header::CONTENT_SECURITY_POLICY], "sandbox");
    assert_eq!(response.headers()[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
    assert_eq!(response.headers()[header::REFERRER_POLICY], "no-referrer");

    let mp4: Arc<dyn Streamer> = Arc::new(FakeStreamer::new().with(MSG, "movie.mp4", "video/mp4", file(50)));
    let response = answer(&*mp4, Kind::Play, Method::GET, &[]).await;
    assert_eq!(response.headers()[header::CONTENT_DISPOSITION], "inline; filename*=UTF-8''movie.mp4");
    let response = answer(&*mp4, Kind::Download, Method::GET, &[]).await;
    assert_eq!(response.headers()[header::CONTENT_DISPOSITION], "attachment; filename*=UTF-8''movie.mp4");
}

#[tokio::test]
async fn a_matching_etag_answers_304_and_head_answers_the_size() {
    let streamer: Arc<dyn Streamer> =
        Arc::new(FakeStreamer::new().with(MSG, "movie.mkv", "video/x-matroska", file(300)));
    let response = answer(&*streamer, Kind::Play, Method::GET, &[("if-none-match", "\"u7\"")]).await;
    assert_eq!(response.status(), 304);
    assert_eq!(response.headers()[header::ETAG], "\"u7\"");
    assert_eq!(response.headers()[header::CACHE_CONTROL], "private, max-age=86400, immutable");
    assert_eq!(response.headers()[header::ACCEPT_RANGES], "bytes");
    assert!(body(response).await.is_empty());

    let response = answer(&*streamer, Kind::Play, Method::GET, &[("if-none-match", "\"x\"")]).await;
    assert_eq!(response.status(), 200);

    let response = answer(&*streamer, Kind::Play, Method::HEAD, &[]).await;
    assert_eq!(response.status(), 200);
    assert_eq!(response.headers()[header::CONTENT_LENGTH], "300");
    assert_eq!(response.headers()[header::CONTENT_TYPE], "video/x-matroska");
    assert!(body(response).await.is_empty());
}

struct Broken(StreamError);

#[async_trait]
impl Streamer for Broken {
    async fn media(&self, _: MsgRef) -> Result<StreamMedia, StreamError> {
        Err(self.0.clone())
    }

    async fn read(&self, _: MsgRef, _: std::ops::Range<u64>, _: Profile) -> Result<ByteStream, StreamError> {
        Err(self.0.clone())
    }

    async fn poster(&self, _: MsgRef) -> Result<Bytes, StreamError> {
        Err(self.0.clone())
    }
}

#[tokio::test]
async fn a_gone_file_is_a_404_and_no_client_is_a_503() {
    let missing: Arc<dyn Streamer> = Arc::new(FakeStreamer::new().with(OTHER, "movie.mkv", "video/mp4", file(4)));
    let response = answer(&*missing, Kind::Play, Method::GET, &[]).await;
    assert_eq!(response.status(), 404);
    assert_eq!(response.headers()[header::CONTENT_TYPE], "application/json");
    assert_eq!(body(response).await, br#"{"error":"file is gone"}"#);

    let busy: Arc<dyn Streamer> = Arc::new(Broken(StreamError::NoClient));
    let response = answer(&*busy, Kind::Play, Method::GET, &[]).await;
    assert_eq!(response.status(), 503);
    assert_eq!(response.headers()[header::RETRY_AFTER], "10");
    assert_eq!(body(response).await, br#"{"error":"no streaming client is available"}"#);
}

struct Guard(Arc<AtomicBool>);

impl Drop for Guard {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

struct Never(Arc<AtomicBool>);

#[async_trait]
impl Streamer for Never {
    async fn media(&self, _: MsgRef) -> Result<StreamMedia, StreamError> {
        Ok(StreamMedia {
            name: "movie.mkv".into(),
            size: 4096,
            mime: "video/x-matroska".into(),
            unique_id: "u1".into(),
            duration: None,
        })
    }

    async fn read(&self, _: MsgRef, _: std::ops::Range<u64>, _: Profile) -> Result<ByteStream, StreamError> {
        let guard = Guard(self.0.clone());
        Ok(futures_util::stream::unfold(guard, |guard| async move { Some((Ok(Bytes::from_static(&[0; 512])), guard)) })
            .boxed())
    }

    async fn poster(&self, _: MsgRef) -> Result<Bytes, StreamError> {
        Err(StreamError::Gone)
    }
}

#[tokio::test]
async fn dropping_the_body_stops_the_telegram_reads() {
    let stopped = Arc::new(AtomicBool::new(false));
    let streamer: Arc<dyn Streamer> = Arc::new(Never(stopped.clone()));
    let mut response = answer(&*streamer, Kind::Play, Method::GET, &[("range", "bytes=0-1023")]).await;
    assert_eq!(response.status(), 206);
    let frame = response.body_mut().frame().await.expect("frame").expect("polled");
    assert_eq!(frame.into_data().expect("data frame"), Bytes::from_static(&[0; 512]));
    assert!(!stopped.load(Ordering::SeqCst));
    drop(response);
    assert!(stopped.load(Ordering::SeqCst));
}

#[test]
fn the_routes_register() {
    let _ = super::routes();
}
