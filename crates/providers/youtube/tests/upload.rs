//! Tests of YouTube upload: the user's own token and scopes, chunked upload with metadata and retries, and folder
//! playlists.

#[path = "support/fake.rs"]
mod fake;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use fake::{Fake, Req, Resp, Stored, pickle};
use rmlx_provider_youtube::YoutubeUpload;
use rmlx_testkit::{Env, fixture_bytes};
use rmlx_types::{
    Content, Destination, FileSet, Link, LinkKind, OptionValue, Settings, TaskCtx, TaskError, UploadJob, Uploader,
};

struct Map(HashMap<&'static str, OptionValue>);

impl Settings for Map {
    fn get(&self, key: &str) -> Option<OptionValue> {
        self.0.get(key).cloned()
    }
}

fn job() -> UploadJob {
    UploadJob::owner(FileSet::default(), Destination::YouTube)
}

fn ctx(env: &Env, stored: Stored) -> TaskCtx {
    TaskCtx { files: Arc::new(stored), ..env.ctx() }
}

fn refusal(error: TaskError) -> (String, String) {
    match error {
        TaskError::Failed { key, args, .. } => (key, args.first().map(|a| a.1.clone()).unwrap_or_default()),
        TaskError::Cancelled => ("cancelled".into(), String::new()),
    }
}

fn uploader() -> YoutubeUpload {
    YoutubeUpload::new(true)
}

#[tokio::test]
async fn the_token_is_the_users_own_and_refreshes_with_youtubes_scopes() {
    let env = Env::start().await.unwrap();
    let up = uploader();

    let Err(nothing) = up.preflight(&job(), &Stored::default()).await else {
        panic!("a user without a token was accepted")
    };
    assert_eq!(refusal(nothing), ("ul_youtube.no_token".into(), "tokens/0.pickle".into()));

    let bot_only = Stored { bot: Some(pickle("bots", "http://127.0.0.1:1/token")), ..Stored::default() };
    let Err(bots) = up.preflight(&job(), &bot_only).await else {
        panic!("the bot's token was accepted for a user's upload")
    };
    assert_eq!(refusal(bots), ("ul_youtube.no_token".into(), "tokens/0.pickle".into()));

    let answer = r#"{"access_token":"at","expires_in":3599,"token_type":"Bearer"}"#;
    let fake = Fake::start(|_| Resp::json(200, answer));
    let own = Stored {
        own: Some(pickle("mine", &format!("{}/token", fake.url()))),
        folder: env.folder(),
        ..Stored::default()
    };
    let Err(TaskError::Failed { key, detail, .. }) = up.upload(&job(), &ctx(&env, own)).await else {
        panic!("an empty file set uploaded a playlist")
    };
    assert_eq!(key, "tg_youtube.empty_folder");
    assert_eq!(detail, "No video files found in ");

    let seen = fake.seen.lock().unwrap().clone();
    assert_eq!(seen.len(), 1, "one token request: the pickle's saved token is never sent");
    let req = &seen[0];
    let form = req.decoded();
    assert_eq!((req.method.as_str(), req.path.as_str()), ("POST", "/token"));
    assert!(
        req.headers.iter().any(|(n, v)| n == "content-type" && v == "application/x-www-form-urlencoded"),
        "{:?}",
        req.headers
    );
    assert!(form.contains("grant_type=refresh_token"), "{form}");
    assert!(form.contains("refresh_token=mine"), "{form}");
    let scopes = "scope=https://www.googleapis.com/auth/youtube.upload https://www.googleapis.com/auth/youtube";
    assert!(form.contains(scopes), "{form}");

    let revoked = r#"{"error":"invalid_grant","error_description":"Token has been expired or revoked."}"#;
    let fake = Fake::start(|_| Resp::json(400, revoked));
    let own = Stored {
        own: Some(pickle("mine", &format!("{}/token", fake.url()))),
        folder: env.folder(),
        ..Stored::default()
    };
    let Err(refused) = up.upload(&job(), &ctx(&env, own)).await else { panic!("a revoked token uploaded") };
    let (key, error) = refusal(refused);
    assert_eq!(key, "ul_youtube.auth_failed");
    assert!(error.contains("invalid_grant"), "{error}");
}

#[derive(Default)]
struct Chunks {
    second_puts: usize,
    accepted: Vec<u8>,
}

fn chunk_answer(req: &Req, chunks: &mut Chunks) -> Resp {
    let range = req
        .headers
        .iter()
        .find(|(name, _)| name == "content-range")
        .map(|(_, value)| value.as_str())
        .unwrap_or_default();
    let hold =
        |end: u64| Resp { status: 308, headers: vec![("Range".into(), format!("bytes=0-{end}"))], body: Vec::new() };
    match range {
        "bytes 0-4194303/9437184" => {
            chunks.accepted.extend_from_slice(&req.body);
            hold(4194303)
        }
        "bytes 4194304-8388607/9437184" => {
            chunks.second_puts += 1;
            if chunks.second_puts == 1 {
                return Resp::json(503, r#"{"error":{"message":"Backend Error"}}"#);
            }
            chunks.accepted.extend_from_slice(&req.body);
            hold(8388607)
        }
        "bytes */9437184" => hold(4194303),
        "bytes 8388608-9437183/9437184" => {
            chunks.accepted.extend_from_slice(&req.body);
            Resp::json(200, r#"{"id":"vid1"}"#)
        }
        other => Resp::json(400, &format!(r#"{{"unexpected":"{other}"}}"#)),
    }
}

#[tokio::test]
async fn a_video_goes_up_in_three_chunks_with_the_users_metadata_and_one_503_is_retried() {
    let env = Env::start().await.unwrap();
    let name = "a".repeat(150);
    let files = FileSet::from(vec![env.file(&name, 9 << 20).unwrap()]);
    let job = UploadJob::owner(files, Destination::YouTube);

    let chunks = Arc::new(Mutex::new(Chunks::default()));
    let base = Arc::new(Mutex::new(String::new()));
    let (state, origin) = (Arc::clone(&chunks), Arc::clone(&base));
    let fake = Fake::start(move |req| {
        let path = req.path.split('?').next().unwrap_or_default();
        if path == "/token" {
            return Resp::json(200, r#"{"access_token":"at","expires_in":3599,"token_type":"Bearer"}"#);
        }
        if req.method == "POST" {
            return Resp {
                status: 200,
                headers: vec![(
                    "Location".into(),
                    format!("{}/upload/youtube/v3/videos?upload_id=s1", origin.lock().unwrap()),
                )],
                body: Vec::new(),
            };
        }
        chunk_answer(req, &mut state.lock().unwrap())
    });
    *base.lock().unwrap() = fake.url().to_owned();

    let settings = Map(HashMap::from([
        ("YT_DESP", OptionValue::Str("<b>hi</b>".into())),
        ("YT_TAGS", OptionValue::List(vec![OptionValue::Str("vlog".into())])),
        ("YT_CATEGORY_ID", OptionValue::Int(22)),
        ("YT_PRIVACY_STATUS", OptionValue::Str("private".into())),
    ]));
    let stored = Stored {
        own: Some(pickle("mine", &format!("{}/token", fake.url()))),
        folder: env.folder(),
        ..Stored::default()
    };
    let ctx = TaskCtx { settings: Arc::new(settings), files: Arc::new(stored), ..env.ctx() };
    let up = uploader().api(fake.url()).retry_wait(Duration::ZERO);

    let uploaded = match up.upload(&job, &ctx).await {
        Ok(uploaded) => uploaded,
        Err(error) => panic!("the video was not uploaded: {error}"),
    };
    assert_eq!(
        uploaded.links,
        vec![Link {
            name: name.clone(),
            url: "https://www.youtube.com/watch?v=vid1".into(),
            kind: LinkKind::View,
            size: Some(9437184),
        }]
    );
    assert_eq!(uploaded.content, Some(Content::Mime("video".into())));
    assert_eq!(uploaded.file_count, 1);
    assert!(!env.folder().join(&name).exists(), "the video's file stays behind");

    let seen = fake.seen.lock().unwrap().clone();
    assert_eq!(seen.len(), 7, "the token, the session and five PUTs");
    let ranges = seen[2..]
        .iter()
        .map(|req| {
            req.headers
                .iter()
                .find(|(name, _)| name == "content-range")
                .map(|(_, value)| value.as_str())
                .unwrap_or_default()
        })
        .collect::<Vec<_>>();
    assert_eq!(
        ranges,
        [
            "bytes 0-4194303/9437184",
            "bytes 4194304-8388607/9437184",
            "bytes */9437184",
            "bytes 4194304-8388607/9437184",
            "bytes 8388608-9437183/9437184",
        ]
    );
    assert!(
        seen[2..].iter().all(|req| req.headers.iter().any(|(n, v)| n == "authorization" && v == "Bearer at")),
        "every upload request carries the access token"
    );
    let session = seen[1].clone();
    assert_eq!(
        (session.method.as_str(), session.path.as_str()),
        ("POST", "/upload/youtube/v3/videos?uploadType=resumable&part=snippet%2Cstatus")
    );
    assert!(
        session.headers.iter().any(|(n, v)| n == "x-upload-content-length" && v == "9437184")
            && session.headers.iter().any(|(n, v)| n == "x-upload-content-type" && v == "application/octet-stream"),
        "{:?}",
        session.headers
    );
    let body: serde_json::Value = serde_json::from_slice(&session.body).unwrap();
    assert_eq!(body["snippet"]["title"], "a".repeat(100), "the title is bounded to 100 characters");
    assert_eq!(body["snippet"]["description"], "bhi/b", "the description loses its markup");
    assert_eq!(body["snippet"]["tags"], serde_json::json!(["vlog"]));
    assert_eq!(body["snippet"]["categoryId"], "22");
    assert_eq!(body["status"]["privacyStatus"], "private");
    assert_eq!(body["status"]["selfDeclaredMadeForKids"], false);

    let held = chunks.lock().unwrap();
    assert_eq!(held.accepted, fixture_bytes(9 << 20), "the bytes YouTube accepted, in order");
}

#[tokio::test]
async fn a_video_survives_more_errors_than_one_chunk_may_have_and_a_last_chunk_taken_in_part() {
    let env = Env::start().await.unwrap();
    let files = FileSet::from(vec![env.file("long.mp4", 9 << 20).unwrap()]);
    let job = UploadJob::owner(files, Destination::YouTube);
    let base = Arc::new(Mutex::new(String::new()));
    let (origin, state) = (Arc::clone(&base), Mutex::new((Vec::new(), HashMap::<usize, u32>::new())));
    let sessions = Arc::new(Mutex::new(0));
    let opened = Arc::clone(&sessions);
    let fake = Fake::start(move |req| {
        if req.path == "/token" {
            return Resp::json(200, r#"{"access_token":"at","expires_in":3599,"token_type":"Bearer"}"#);
        }
        if req.method == "POST" {
            *opened.lock().unwrap() += 1;
            let session = format!("{}/upload/youtube/v3/videos?upload_id=s1", origin.lock().unwrap());
            return Resp { status: 200, headers: vec![("Location".into(), session)], body: Vec::new() };
        }
        let mut state = state.lock().unwrap();
        let (held, failed) = &mut *state;
        if !req.body.is_empty() {
            let tries = failed.entry(held.len()).or_default();
            *tries += 1;
            if *tries <= 2 {
                return Resp::json(503, r#"{"error":{"message":"Backend Error"}}"#);
            }
            let last = held.len() == 8 << 20;
            held.extend_from_slice(if last { &req.body[..1 << 19] } else { &req.body });
            if held.len() == 9 << 20 {
                return Resp::json(200, r#"{"id":"vid1"}"#);
            }
        }
        let range = (!held.is_empty()).then(|| ("Range".into(), format!("bytes=0-{}", held.len() - 1)));
        Resp { status: 308, headers: range.into_iter().collect(), body: Vec::new() }
    });
    *base.lock().unwrap() = fake.url().to_owned();
    let stored = Stored {
        own: Some(pickle("mine", &format!("{}/token", fake.url()))),
        folder: env.folder(),
        ..Stored::default()
    };
    let ctx = TaskCtx { settings: Arc::new(Map(HashMap::new())), files: Arc::new(stored), ..env.ctx() };
    let uploaded = uploader().api(fake.url()).retry_wait(Duration::ZERO).upload(&job, &ctx).await.unwrap();
    assert_eq!(uploaded.links[0].url, "https://www.youtube.com/watch?v=vid1");
    assert_eq!(*sessions.lock().unwrap(), 1, "the upload started over");
}

#[tokio::test]
async fn two_files_make_one_playlist_with_two_items_and_its_url() {
    let env = Env::start().await.unwrap();
    std::fs::create_dir_all(env.folder().join("clips")).unwrap();
    let entry = |name: &str| env.file(&format!("clips/{name}"), 2048).unwrap();
    let files = FileSet::from(vec![entry("a.mp4"), entry("b.mp4"), entry("c.mp4")]);
    let job = UploadJob::owner(files, Destination::YouTube);

    let starts = Arc::new(Mutex::new(0u32));
    let base = Arc::new(Mutex::new(String::new()));
    let (count, origin) = (Arc::clone(&starts), Arc::clone(&base));
    let fake = Fake::start(move |req| {
        let route = req.path.split('?').next().unwrap_or_default();
        if route == "/token" {
            return Resp::json(200, r#"{"access_token":"at","expires_in":3599,"token_type":"Bearer"}"#);
        }
        if route == "/youtube/v3/playlists" {
            return Resp::json(200, r#"{"id":"PL1"}"#);
        }
        if route == "/youtube/v3/playlistItems" {
            return Resp::json(200, "{}");
        }
        if route == "/upload/youtube/v3/videos" && req.method == "POST" {
            let nth = {
                let mut starts = count.lock().unwrap();
                *starts += 1;
                *starts
            };
            if nth == 3 {
                return Resp::json(403, r#"{"error":{"message":"quotaExceeded"}}"#);
            }
            return Resp {
                status: 200,
                headers: vec![(
                    "Location".into(),
                    format!("{}/upload/youtube/v3/videos?upload_id={nth}", origin.lock().unwrap()),
                )],
                body: Vec::new(),
            };
        }
        if req.method == "PUT" {
            return match req.path.split("upload_id=").nth(1) {
                Some("1") => Resp::json(200, r#"{"id":"v1"}"#),
                Some("2") => Resp::json(200, r#"{"id":"v2"}"#),
                _ => Resp::json(400, r#"{"error":{"message":"unexpected session"}}"#),
            };
        }
        Resp::json(400, r#"{"error":{"message":"unexpected"}}"#)
    });
    *base.lock().unwrap() = fake.url().to_owned();

    let settings = Map(HashMap::from([("YT_PRIVACY_STATUS", OptionValue::Str("private".into()))]));
    let stored = Stored {
        own: Some(pickle("mine", &format!("{}/token", fake.url()))),
        folder: env.folder(),
        ..Stored::default()
    };
    let ctx = TaskCtx { settings: Arc::new(settings), files: Arc::new(stored), ..env.ctx() };
    let up = uploader().api(fake.url()).retry_wait(Duration::ZERO);

    let uploaded = match up.upload(&job, &ctx).await {
        Ok(uploaded) => uploaded,
        Err(error) => panic!("the folder was not uploaded: {error}"),
    };
    assert_eq!(
        uploaded.links,
        vec![Link {
            name: "clips".into(),
            url: "https://www.youtube.com/playlist?list=PL1".into(),
            kind: LinkKind::View,
            size: None,
        }]
    );
    assert_eq!(uploaded.content, Some(Content::Folder));
    assert_eq!(uploaded.file_count, 2);
    assert!(!env.folder().join("clips/a.mp4").exists(), "an uploaded video's file stays behind");
    assert!(!env.folder().join("clips/b.mp4").exists(), "an uploaded video's file stays behind");
    assert!(env.folder().join("clips/c.mp4").exists(), "a video that failed was deleted");

    let seen = fake.seen.lock().unwrap().clone();
    let body = |req: &Req| serde_json::from_slice::<serde_json::Value>(&req.body).unwrap();
    fn route(req: &Req) -> &str {
        req.path.split('?').next().unwrap_or_default()
    }

    let made = seen.iter().find(|r| route(r) == "/youtube/v3/playlists").expect("no playlist was created");
    let playlist = body(made);
    assert_eq!(playlist["snippet"]["title"], "clips");
    assert_eq!(playlist["snippet"]["description"], "");
    assert_eq!(playlist["status"]["privacyStatus"], "private");

    let titles: Vec<_> = seen
        .iter()
        .filter(|r| r.method == "POST" && route(r) == "/upload/youtube/v3/videos")
        .map(|r| body(r)["snippet"]["title"].as_str().expect("a title").to_owned())
        .collect();
    assert_eq!(titles, ["a".to_owned(), "b".to_owned(), "c".to_owned()], "a video is titled by its stem");

    let items: Vec<_> = seen.iter().filter(|r| route(r) == "/youtube/v3/playlistItems").collect();
    assert_eq!(items.len(), 2, "only the videos that went up are added");
    for (item, video) in items.iter().zip(["v1", "v2"]) {
        let added = body(item);
        assert_eq!(added["snippet"]["playlistId"], "PL1");
        assert_eq!(added["snippet"]["resourceId"]["kind"], "youtube#video");
        assert_eq!(added["snippet"]["resourceId"]["videoId"], video);
    }
}
