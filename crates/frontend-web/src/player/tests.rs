//! Tests the subtitle, tracks, poster, m3u and player page routes over minted streams and fakes.

use std::ops::Range;
use std::sync::Arc;

use async_trait::async_trait;
use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use axum::response::Response;
use bytes::Bytes;
use http_body_util::BodyExt as _;
use rmlx_engine::core::streams::{Mint, NewPlaylist};
use rmlx_store::Poster;
use rmlx_testkit::{FakeStreamProbe, FakeStreamer};
use rmlx_types::{
    ByteStream, MsgRef, Profile, StreamError, StreamMedia, StreamProbe, Streamer, Surface, Track, Tracks,
};
use tower::ServiceExt as _;

use crate::testing::{Harness, OWNER};

const MSG: MsgRef = MsgRef { chat: -100, message: 7 };

async fn harness() -> Harness {
    let mut h = Harness::new("").await;
    h.web.streamer =
        Some(Arc::new(FakeStreamer::new().with(MSG, "movie.mkv", "video/x-matroska", Bytes::from_static(b"a video"))));
    h
}

fn app(h: &Harness) -> Router {
    crate::player::routes().with_state(h.web.clone())
}

async fn mint(h: &Harness, poster: Option<Poster>) -> String {
    let actor = h.actor(OWNER, Surface::Telegram).await;
    h.web.core.stream_mint(&actor, None, MSG, Mint { poster, ..Mint::default() }).await.unwrap()
}

fn get(uri: String) -> Request<Body> {
    Request::builder().method(Method::GET).uri(uri).body(Body::empty()).unwrap()
}

fn get_matching(uri: String, tag: &str) -> Request<Body> {
    Request::builder().method(Method::GET).uri(uri).header(header::IF_NONE_MATCH, tag).body(Body::empty()).unwrap()
}

async fn text(response: Response) -> String {
    String::from_utf8_lossy(&response.into_body().collect().await.unwrap().to_bytes()).into_owned()
}

#[tokio::test]
async fn a_subtitle_track_streams_as_vtt_and_is_then_cached() {
    let mut h = harness().await;
    h.web.probe =
        Some(Arc::new(FakeStreamProbe { tracks: Tracks::default(), vtt: vec!["WEBVTT".into(), "hello world".into()] })
            as Arc<dyn StreamProbe>);
    let token = mint(&h, None).await;
    let app = app(&h);
    let vtt = "WEBVTT\nhello world\n";
    let tag = format!("\"-100-7-1-{}\"", vtt.len());

    let response = app.clone().oneshot(get(format!("/subs/{token}/40"))).await.unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);

    let response = app.clone().oneshot(get(format!("/subs/{token}/1.vtt"))).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CONTENT_TYPE], "text/vtt; charset=utf-8");
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    assert_eq!(text(response).await, vtt);

    let response = app.clone().oneshot(get(format!("/subs/{token}/1"))).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::ETAG], tag.as_str());
    assert_eq!(response.headers()[header::CACHE_CONTROL], "private, max-age=86400");
    assert_eq!(text(response).await, vtt);

    let response = app.clone().oneshot(get_matching(format!("/subs/{token}/1"), &tag)).await.unwrap();
    assert_eq!(response.status(), StatusCode::NOT_MODIFIED);
    assert_eq!(response.headers()[header::ETAG], tag.as_str());
}

#[tokio::test]
async fn the_tracks_route_answers_the_probed_tracks() {
    let mut h = harness().await;
    let tracks = Tracks {
        audio: vec![Track { index: 0, title: "English (AAC, 5.1)".into(), codec: Some("aac".into()) }],
        subtitle: vec![Track { index: 0, title: "English".into(), codec: None }],
    };
    h.web.probe = Some(Arc::new(FakeStreamProbe { tracks: tracks.clone(), vtt: vec![] }) as Arc<dyn StreamProbe>);
    let token = mint(&h, None).await;

    let response = app(&h).oneshot(get(format!("/api/tracks/{token}"))).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "private, max-age=3600");
    assert_eq!(response.headers()[header::ETAG], "\"tracks--100-7\"");
    assert_eq!(response.headers()[header::CONTENT_SECURITY_POLICY], "sandbox");
    assert_eq!(text(response).await, serde_json::to_string(&tracks).unwrap());
}

#[tokio::test]
async fn a_missing_poster_is_no_artwork_and_a_url_poster_redirects() {
    let mut h = harness().await;
    h.web.probe = Some(Arc::new(FakeStreamProbe::default()) as Arc<dyn StreamProbe>);

    let token = mint(&h, None).await;
    let response = app(&h).oneshot(get(format!("/poster/{token}"))).await.unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);

    let linked = mint(&h, Some(Poster::Url("https://example.com/p.jpg".into()))).await;
    let response = app(&h).oneshot(get(format!("/poster/{linked}"))).await.unwrap();
    assert_eq!(response.status(), StatusCode::FOUND);
    assert_eq!(response.headers()[header::LOCATION], "https://example.com/p.jpg");
    assert_eq!(response.headers()[header::CONTENT_SECURITY_POLICY], "sandbox");

    let own = mint(&h, Some(Poster::Url("http://bot.example:8080/qbit/api".into()))).await;
    let mut request = get(format!("/poster/{own}"));
    request.headers_mut().insert(header::HOST, "bot.example".parse().unwrap());
    assert_eq!(app(&h).oneshot(request).await.unwrap().status(), StatusCode::NOT_FOUND, "never this site's own pages");

    let script = mint(&h, Some(Poster::Url("javascript:alert(1)".into()))).await;
    let response = app(&h).oneshot(get(format!("/poster/{script}"))).await.unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

struct PosterOnly(Bytes);

#[async_trait]
impl Streamer for PosterOnly {
    async fn media(&self, _: MsgRef) -> Result<StreamMedia, StreamError> {
        Err(StreamError::Gone)
    }

    async fn read(&self, _: MsgRef, _: Range<u64>, _: Profile) -> Result<ByteStream, StreamError> {
        Err(StreamError::Gone)
    }

    async fn poster(&self, _: MsgRef) -> Result<Bytes, StreamError> {
        Ok(self.0.clone())
    }
}

#[tokio::test]
async fn a_poster_past_the_cap_is_no_artwork() {
    let mut h = Harness::new("").await;
    h.web.streamer = Some(Arc::new(PosterOnly(Bytes::from(vec![0; 8 * 1024 * 1024 + 1]))));
    let token = mint(&h, None).await;
    let response = app(&h).oneshot(get(format!("/poster/{token}"))).await.unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn an_m3u_lists_the_playable_items_with_no_control_characters() {
    let mut h = Harness::new("").await;
    let msgs =
        [MsgRef { chat: -100, message: 1 }, MsgRef { chat: -100, message: 2 }, MsgRef { chat: -100, message: 3 }];
    h.web.streamer = Some(Arc::new(
        FakeStreamer::new()
            .with(msgs[0], "First\nPart.mkv", "video/x-matroska", Bytes::from_static(b"a"))
            .with(msgs[1], "Second.mkv", "video/x-matroska", Bytes::from_static(b"b"))
            .with(msgs[2], "Notes.pdf", "application/pdf", Bytes::from_static(b"c")),
    ));
    let actor = h.actor(OWNER, Surface::Telegram).await;
    let (token, items) = h
        .web
        .core
        .playlist_add(
            &actor,
            None,
            NewPlaylist { name: "My\nShow".into(), items: msgs.to_vec(), ..NewPlaylist::default() },
        )
        .await
        .unwrap();
    let response = app(&h)
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/m3u/{token}"))
                .header(header::HOST, "bot.example")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CONTENT_TYPE], "application/x-mpegurl");
    assert_eq!(response.headers()[header::CACHE_CONTROL], "private, max-age=300");
    assert_eq!(response.headers()[header::CONTENT_SECURITY_POLICY], "sandbox");
    let disposition = response.headers()[header::CONTENT_DISPOSITION].to_str().unwrap();
    assert_eq!(disposition, "inline; filename*=UTF-8''My%20Show.m3u");
    let body = text(response).await;
    assert_eq!(
        body,
        format!(
            "#EXTM3U\n#EXTINF:-1,First Part.mkv\nhttp://bot.example/stream/{}\n#EXTINF:-1,Second.mkv\nhttp://bot.example/stream/{}\n",
            items[0], items[1]
        )
    );
}

#[tokio::test]
async fn the_pages_run_only_files_and_a_merge_token_has_its_meta() {
    let mut h = Harness::new("").await;
    let msgs = [MsgRef { chat: -100, message: 21 }, MsgRef { chat: -100, message: 22 }];
    h.web.streamer = Some(Arc::new(
        FakeStreamer::new().with(msgs[0], "Show.part1.mkv", "video/x-matroska", Bytes::from_static(b"a")).with(
            msgs[1],
            "Show.part2.mkv",
            "video/x-matroska",
            Bytes::from_static(b"b"),
        ),
    ));
    let actor = h.actor(OWNER, Surface::Telegram).await;
    let new = NewPlaylist {
        name: "Show".into(),
        items: msgs.to_vec(),
        merged: true,
        durations: vec![600, 600],
        ..NewPlaylist::default()
    };
    let (token, _) = h.web.core.playlist_add(&actor, None, new).await.unwrap();

    let page = h.send(get(format!("/xstrm/{token}"))).await;
    assert_eq!(page.status(), StatusCode::OK);
    let csp = page.headers()[header::CONTENT_SECURITY_POLICY].to_str().unwrap().to_owned();
    assert!(
        csp.contains("@libmedia/avplayer@1.3.1/ https://cdn.jsdelivr.net/gh/zhaohappy/libmedia@1.3.1/dist/")
            && csp.contains("img-src 'self' data: blob: https: http:")
            && csp.contains("script-src 'self' blob: 'wasm-unsafe-eval'"),
        "{csp}"
    );
    let html = text(page).await;
    assert!(html.contains("<meta name=\"brand\" content=\"RMLX\">"));
    for script in html.split("<script").skip(1) {
        assert!(
            script.trim_start().starts_with("type=\"module\" src=") || script.trim_start().starts_with("src="),
            "{script:.60}"
        );
    }
    let list = h.send(get(format!("/playlist/{token}"))).await;
    assert!(!list.headers()[header::CONTENT_SECURITY_POLICY].to_str().unwrap().contains("avplayer"));
    assert_eq!(h.send(get("/xstrm/a!b".into())).await.status(), StatusCode::NOT_FOUND);

    let entry = h.send(get("/assets/vendor/videojs/video-minimal.js".into())).await;
    assert_eq!(entry.headers()[header::CONTENT_TYPE], "text/javascript");
    let entry = text(entry).await;
    let chunks: Vec<&str> = entry.split("from\"./").skip(1).filter_map(|rest| rest.split('"').next()).collect();
    assert!(chunks.len() > 5);
    for chunk in chunks {
        let got = h.send(get(format!("/assets/vendor/videojs/{chunk}"))).await;
        assert_eq!(got.status(), StatusCode::OK, "{chunk}");
    }

    let meta = h.send(get(format!("/api/stream/{token}"))).await;
    assert_eq!(meta.status(), StatusCode::OK);
    let meta: serde_json::Value = serde_json::from_str(&text(meta).await).unwrap();
    assert_eq!(meta["duration"], 1197);
    assert_eq!(meta["merge"]["parts"][1]["start"], 600);
    assert_eq!(meta["merge"]["parts"][1]["trim"], 3);
    let merge = h.send(get(format!("/api/merge/{token}"))).await;
    assert_eq!(merge.headers()[header::ETAG], format!("\"merge-{token}-2\"").as_str());
}
