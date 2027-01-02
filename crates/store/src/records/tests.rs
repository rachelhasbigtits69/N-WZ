//! Tests that every record collection round-trips through a store, older stored forms load unchanged, and clearing
//! plugin data is scoped.

use std::collections::BTreeMap;
use std::fmt::Debug;

use rmlx_types::{
    ChatRef, Destination, EngineHint, Left, MsgRef, Origin, Secret, Sent, Source, State, StepId, Surface, TaskId,
    TaskOptions, TaskSpec, TokenScope, Uploaded, UserId,
};
use serde_json::json;

use super::*;
use crate::Sqlite;

async fn round_trip<R: Record + PartialEq + Debug>(store: &dyn Store, record: R) {
    let key = record.key();
    store.save(&record).await.unwrap();
    assert_eq!(store.load::<R>(&key).await.unwrap().as_ref(), Some(&record));
    store.remove::<R>(&key).await.unwrap();
    assert_eq!(store.load::<R>(&key).await.unwrap(), None);
    store.save(&record).await.unwrap();
    assert_eq!(store.load_all::<R>().await.unwrap(), [record]);
}

#[tokio::test]
async fn each_collection_round_trips() {
    let dir = tempfile::tempdir().unwrap();
    let db = Sqlite::open(dir.path().join("cache.db")).await.unwrap();
    round_trip_all(&db).await;
    db.close().await;
}

#[test]
fn a_user_from_before_the_split_grants_loads() {
    let load = |role| {
        let old = serde_json::json!({ "id": 1, "role": role, "blacklist": null, "settings": {}, "session": null });
        let user: User = serde_json::from_value(old).unwrap();
        (user.authorized, user.sudo)
    };
    assert_eq!(load(serde_json::json!("Sudo")), (false, true));
    assert_eq!(load(serde_json::json!("User")), (true, false));
    assert_eq!(load(serde_json::Value::Null), (false, false));
    let user: User = serde_json::from_value(serde_json::json!({ "id": 1, "settings": {} })).unwrap();
    assert_eq!((user.authorized, user.sudo, user.web, user.verified), (false, false, false, None));
}

pub(crate) async fn round_trip_all(store: &dyn Store) {
    let chat = ChatRef { chat: -100, thread: Some(7) };

    round_trip(store, Setting { key: "LEECH_SPLIT_SIZE".into(), value: OptionValue::Int(2_000_000_000) }).await;
    round_trip(
        store,
        User {
            id: UserId(1),
            authorized: true,
            sudo: true,
            web: true,
            blacklist: Some(Blacklist::Until(1_900_000_000)),
            settings: BTreeMap::from([("LEECH_PREFIX".into(), OptionValue::Str("[RMLX]".into()))]),
            session: Some(Secret::new("session-string")),
            verified: Some(Verified::Until(1_900_000_000)),
        },
    )
    .await;
    round_trip(store, Identity { id: "telegram:123456".into(), user: UserId(1) }).await;
    round_trip(store, Chat { chat, authorized: true, dump: false }).await;
    round_trip(
        store,
        StoredTask {
            id: TaskId(9),
            spec: TaskSpec {
                owner: UserId(1),
                origin: Origin::Telegram { chat, message: 3 },
                source: Source::Magnet("magnet:?xt=urn:btih:abc".into()),
                engine: EngineHint::Auto,
                opts: TaskOptions::default(),
                dest: Destination::leech(),
            },
            state: State::Processing(StepId::Extract),
            paid: 5,
            sent: Some(Sent {
                name: "Show".into(),
                size: 9,
                uploaded: Uploaded { file_count: 1, ..Uploaded::default() },
                left: Left { torrent: "ab".into(), files: vec![1, 2], total: 30, count: 3 },
            }),
        },
    )
    .await;
    round_trip(store, PmUser { user: UserId(1) }).await;
    round_trip(
        store,
        RssFeed {
            user: UserId(1),
            title: "news".into(),
            link: Secret::new("https://example.com/rss"),
            last_link: Some("https://example.com/item-9".into()),
            last_title: Some("item 9".into()),
            include: vec![vec!["1080p".into(), "x265".into()]],
            exclude: vec![vec!["cam".into()]],
            paused: false,
            command: Some("/leech -up gd".into()),
            sensitive: false,
            tag: Some("@sub".into()),
        },
    )
    .await;
    let message = MsgRef { chat: -100, message: 5 };
    round_trip(
        store,
        Stream {
            token: "a1b2".into(),
            message,
            expires: 1_900_000_000,
            poster: Some(Poster::Message(MsgRef { chat: -100, message: 6 })),
            playlist: Some(("c3".into(), 1)),
        },
    )
    .await;
    round_trip(
        store,
        Playlist {
            token: "c3".into(),
            streams: vec!["a1b2".into()],
            expires: 1_900_000_000,
            name: "Show".into(),
            merged: true,
            durations: vec![600, 300],
            trims: vec![0, 4],
            poster: Some(Poster::Url("https://example.com/p.jpg".into())),
        },
    )
    .await;
    round_trip(store, StreamIndex { message, token: "a1b2".into() }).await;
    let day = "2030-03-17".into();
    round_trip(store, Usage { user: UserId(1), day, tasks: 2, mirrored: 5, leeched: 0, last: 1_900_000_000 }).await;
    round_trip(
        store,
        Session {
            hash: "ab".repeat(32),
            user: UserId(1),
            csrf: "csrf".into(),
            created: 1_900_000_000,
            seen: 1_900_000_100,
            expires: 1_902_592_000,
        },
    )
    .await;
    round_trip(
        store,
        ApiToken {
            id: "t1".into(),
            hash: "cd".repeat(32),
            user: UserId(1),
            scope: TokenScope::Tasks,
            name: "bot".into(),
            created: 1_900_000_000,
            expires: Some(1_900_086_400),
            last_used: None,
        },
    )
    .await;
    round_trip(
        store,
        Plugin {
            name: "imdb".into(),
            source: "https://example.com/imdb.wasm".into(),
            version: "1.0.0".into(),
            sha256: "00".repeat(32),
            enabled: true,
            permissions: vec!["net:imdb.com".into()],
            settings: BTreeMap::new(),
        },
    )
    .await;
    round_trip(store, PluginKv { plugin: "imdb".into(), key: "cache:tt1".into(), value: "{}".into() }).await;

    round_trip(
        store,
        AuditEntry {
            time: 1_900_000_000_000,
            seq: 2,
            actor: UserId(1),
            surface: Surface::Telegram,
            action: "shell".into(),
            target: "ls".into(),
            result: "ok".into(),
        },
    )
    .await;
    let keys = r#"{"THUMBNAIL":{"$binary":{"base64":"AAE=","subType":"00"}},"a.b":1}"#.into();
    round_trip(store, Legacy { source: "users".into(), id: "123".into(), keys }).await;

    assert_eq!(Chat::key_of(chat), "-100:7");
    assert_eq!(StreamIndex::key_of(message), "-100:5");
}

#[test]
fn records_stored_before_the_split_load_unchanged() {
    fn same<R: Record + PartialEq + Debug>(doc: serde_json::Value, expected: &R) {
        assert_eq!(&serde_json::from_value::<R>(doc.clone()).unwrap(), expected);
        assert_eq!(serde_json::to_value(expected).unwrap(), doc);
    }
    let chat = ChatRef { chat: -100, thread: Some(7) };
    same(json!({ "key": "A", "value": 2 }), &Setting { key: "A".into(), value: OptionValue::Int(2) });
    same(
        json!({ "id": 1, "authorized": true, "sudo": false, "web": false, "blacklist": { "Until": 5 }, "settings": {},
                "session": null, "verified": "Login" }),
        &User {
            id: UserId(1),
            authorized: true,
            sudo: false,
            web: false,
            blacklist: Some(Blacklist::Until(5)),
            settings: BTreeMap::new(),
            session: None,
            verified: Some(Verified::Login),
        },
    );
    same(json!({ "id": "telegram:1", "user": 1 }), &Identity { id: "telegram:1".into(), user: UserId(1) });
    same(
        json!({ "chat": { "chat": -100, "thread": 7 }, "authorized": true, "dump": false }),
        &Chat { chat, authorized: true, dump: false },
    );
    same(json!({ "user": 1 }), &PmUser { user: UserId(1) });
    same(
        json!({ "token": "a", "message": { "chat": -100, "message": 5 }, "expires": 9 }),
        &Stream {
            token: "a".into(),
            message: MsgRef { chat: -100, message: 5 },
            expires: 9,
            poster: None,
            playlist: None,
        },
    );
    same(
        json!({ "token": "c", "streams": ["a"], "expires": 9 }),
        &Playlist {
            token: "c".into(),
            streams: vec!["a".into()],
            expires: 9,
            name: String::new(),
            merged: false,
            durations: vec![],
            trims: vec![],
            poster: None,
        },
    );
}

pub(crate) async fn clear_one_plugins_kv(store: &dyn Store) {
    for (plugin, key) in [("imdb", "a"), ("imdb", "b:c"), ("imdbx", "a"), ("anilist", "a")] {
        store.save(&PluginKv { plugin: plugin.into(), key: key.into(), value: "1".into() }).await.unwrap();
    }
    store.clear_plugin_kv("imdb").await.unwrap();
    let mut left: Vec<String> = store.load_all::<PluginKv>().await.unwrap().iter().map(Record::key).collect();
    left.sort();
    assert_eq!(left, ["anilist:a", "imdbx:a"]);
}

#[tokio::test]
async fn clearing_one_plugins_kv_keeps_the_others() {
    let dir = tempfile::tempdir().unwrap();
    let db = Sqlite::open(dir.path().join("cache.db")).await.unwrap();
    clear_one_plugins_kv(&db).await;
    db.close().await;
}
