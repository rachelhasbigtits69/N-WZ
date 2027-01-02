//! Tests of the MongoDB store: outages, rebuild, seeding, concurrent writes, schema versions and sealing.

use serde_json::json;

use super::*;

async fn hot(dir: &tempfile::TempDir) -> Sqlite {
    Sqlite::open(dir.path().join("cache.db")).await.unwrap()
}

#[tokio::test]
async fn down_mongodb_serves_reads_and_refuses_writes() {
    let dir = tempfile::tempdir().unwrap();
    let sqlite = hot(&dir).await;
    sqlite.put(Collection::Settings, "k", &json!(1)).await.unwrap();
    let store = Mongo::open("mongodb://127.0.0.1:1/?serverSelectionTimeoutMS=100", "rmlx", sqlite, None).await.unwrap();

    assert!(matches!(store.mode(), Mode::MongoUnreachable(reason) if !reason.is_empty()));
    assert_eq!(store.get(Collection::Settings, "k").await.unwrap(), Some(json!(1)));
    assert!(matches!(store.ping().await, Err(StoreError::Mongo(_))), "the hot copy answers, MongoDB doesn't");
    assert!(matches!(store.put(Collection::Settings, "k", &json!(2)).await, Err(StoreError::Mongo(_))));
    assert!(matches!(store.put_file("a", b"x").await, Err(StoreError::Mongo(_))));
    assert_eq!(store.get(Collection::Settings, "k").await.unwrap(), Some(json!(1)));
    assert_eq!(store.file("a").await.unwrap(), None);
    store.close().await;
}

#[tokio::test]
async fn unresolvable_srv_url_falls_back_to_the_hot_copy() {
    let dir = tempfile::tempdir().unwrap();
    let url = "mongodb+srv://rmlx.invalid/?serverSelectionTimeoutMS=100";
    let store = Mongo::open(url, "rmlx", hot(&dir).await, None).await.unwrap();
    assert_eq!(store.get(Collection::Settings, "k").await.unwrap(), None);
    store.close().await;
}

#[tokio::test]
async fn malformed_url_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    assert!(Mongo::open("not-a-url", "rmlx", hot(&dir).await, None).await.is_err());
}

#[tokio::test]
async fn each_record_round_trips_through_mongodb() {
    let name = database("records");
    let dir = tempfile::tempdir().unwrap();
    let store = Mongo::open(&url(), &name, hot(&dir).await, None).await.unwrap();
    crate::records::tests::round_trip_all(&store).await;
    let mut written = Vec::new();
    for c in Collection::ALL {
        written.push(store.list(c).await.unwrap());
    }
    store.close().await;

    let fresh = tempfile::tempdir().unwrap();
    let store = Mongo::open(&url(), &name, hot(&fresh).await, None).await.unwrap();
    for (c, written) in Collection::ALL.into_iter().zip(written) {
        assert_eq!(store.list(c).await.unwrap(), written, "{}", c.name());
    }
    store.close().await;
    store.db.get().unwrap().drop().await.unwrap();
}

#[tokio::test]
async fn clearing_one_plugins_kv_keeps_the_others_in_mongodb() {
    let dir = tempfile::tempdir().unwrap();
    let store = Mongo::open(&url(), &database("plugin_kv"), hot(&dir).await, None).await.unwrap();
    crate::records::tests::clear_one_plugins_kv(&store).await;
    store.close().await;
    store.db.get().unwrap().drop().await.unwrap();
}

fn url() -> String {
    std::env::var("RMLX_TEST_MONGO_URL").expect("RMLX_TEST_MONGO_URL names the test MongoDB")
}

fn database(test: &str) -> String {
    format!("rmlx_{test}_{}", std::process::id())
}

#[tokio::test]
async fn failed_write_leaves_the_hot_copy_unchanged_and_restart_rebuilds_it() {
    let name = database("rebuild");
    let first = tempfile::tempdir().unwrap();
    let store = Mongo::open(&url(), &name, hot(&first).await, None).await.unwrap();
    store.ping().await.unwrap();
    store.put(Collection::Users, "1", &json!({ "id": 1 })).await.unwrap();
    store.put_file("thumbs/1.jpg", b"jpeg").await.unwrap();
    let too_big = json!("x".repeat(17 << 20));
    assert!(matches!(store.put(Collection::Users, "2", &too_big).await, Err(StoreError::Mongo(_))));
    assert_eq!(store.get(Collection::Users, "2").await.unwrap(), None);
    store.close().await;

    let second = tempfile::tempdir().unwrap();
    let store = Mongo::open(&url(), &name, hot(&second).await, None).await.unwrap();
    assert_eq!(store.get(Collection::Users, "1").await.unwrap(), Some(json!({ "id": 1 })));
    let file = store.file("thumbs/1.jpg").await.unwrap().unwrap();
    assert_eq!(std::fs::read(file).unwrap(), b"jpeg");
    store.close().await;
    store.db.get().unwrap().drop().await.unwrap();
}

#[tokio::test]
async fn an_empty_mongodb_is_seeded_from_the_hot_copy() {
    let name = database("seed");
    let dir = tempfile::tempdir().unwrap();
    let sqlite = hot(&dir).await;
    crate::records::tests::round_trip_all(&sqlite).await;
    sqlite.put_file("thumbs/1.jpg", b"jpeg").await.unwrap();
    let mut written = Vec::new();
    for c in Collection::ALL {
        written.push(sqlite.list(c).await.unwrap());
    }

    let store = Mongo::open(&url(), &name, sqlite, None).await.unwrap();
    assert_eq!(store.mode(), Mode::Mongo);
    for (c, written) in Collection::ALL.into_iter().zip(&written) {
        assert_eq!(&store.list(c).await.unwrap(), written, "{}", c.name());
    }
    store.close().await;

    let fresh = tempfile::tempdir().unwrap();
    let store = Mongo::open(&url(), &name, hot(&fresh).await, None).await.unwrap();
    for (c, written) in Collection::ALL.into_iter().zip(&written) {
        assert_eq!(&store.list(c).await.unwrap(), written, "{}", c.name());
    }
    let file = store.file("thumbs/1.jpg").await.unwrap().unwrap();
    assert_eq!(std::fs::read(file).unwrap(), b"jpeg");
    store.close().await;
    store.db.get().unwrap().drop().await.unwrap();
}

#[tokio::test]
async fn seeding_skips_what_mongodb_refuses() {
    let name = database("refused");
    let dir = tempfile::tempdir().unwrap();
    let sqlite = hot(&dir).await;
    sqlite.put(Collection::Tasks, "big", &json!("x".repeat(17 << 20))).await.unwrap();
    sqlite.put(Collection::Settings, "huge", &json!(u64::MAX)).await.unwrap();
    sqlite.put(Collection::Users, "1", &json!({ "id": 1 })).await.unwrap();
    sqlite.put_file("big.bin", &vec![0; 17 << 20]).await.unwrap();
    sqlite.put_file("thumbs/1.jpg", b"jpeg").await.unwrap();

    let store = Mongo::open(&url(), &name, sqlite, None).await.unwrap();
    assert_eq!(store.mode(), Mode::Mongo);
    assert_eq!(store.get(Collection::Users, "1").await.unwrap(), Some(json!({ "id": 1 })));
    assert!(store.file("thumbs/1.jpg").await.unwrap().is_some());
    store.put(Collection::Users, "2", &json!({ "id": 2 })).await.unwrap();
    let huge = store.put(Collection::Settings, "huge", &json!(u64::MAX)).await.unwrap_err();
    assert!(matches!(huge, StoreError::Bson(_)), "{huge:?}");
    store.close().await;
    store.db.get().unwrap().drop().await.unwrap();
}

#[tokio::test]
async fn concurrent_writes_leave_mongodb_and_the_hot_copy_alike() {
    let name = database("order");
    let dir = tempfile::tempdir().unwrap();
    let store = std::sync::Arc::new(Mongo::open(&url(), &name, hot(&dir).await, None).await.unwrap());
    for round in 0..20 {
        let mut writes = tokio::task::JoinSet::new();
        for n in 0..8 {
            let store = std::sync::Arc::clone(&store);
            writes.spawn(async move { store.put(Collection::Settings, "k", &json!(n)).await.unwrap() });
        }
        writes.join_all().await;
        let db = store.db.get().unwrap();
        let stored = entries(db, Collection::Settings).find_one(doc! { "_id": "k" }).await.unwrap().unwrap();
        let hot = store.get(Collection::Settings, "k").await.unwrap();
        assert_eq!(hot, Some(stored.doc.into_relaxed_extjson()), "round {round}");
    }
    store.close().await;
    store.db.get().unwrap().drop().await.unwrap();
}

#[tokio::test]
async fn newer_schema_is_refused() {
    let name = database("schema");
    let dir = tempfile::tempdir().unwrap();
    let store = Mongo::open(&url(), &name, hot(&dir).await, None).await.unwrap();
    store
        .db
        .get()
        .unwrap()
        .collection::<Document>("meta")
        .update_one(doc! { "_id": "schema" }, doc! { "$set": { "version": 99 } })
        .await
        .unwrap();
    store.close().await;

    let err = Mongo::open(&url(), &name, hot(&dir).await, None).await.unwrap_err();
    let version = rmlx_types::VERSION;
    assert_eq!(
        err.to_string(),
        format!("the database has schema 99, newer than the {SCHEMA} this binary knows; run RMLX {version} or newer")
    );
    store.db.get().unwrap().drop().await.unwrap();
}

#[tokio::test]
async fn master_key_seals_secrets_on_their_way_to_mongodb() {
    let key = || Some(crate::MasterKey::parse(&"ab".repeat(32)).unwrap());
    let name = database("sealed");
    let dir = tempfile::tempdir().unwrap();
    let store = Mongo::open(&url(), &name, hot(&dir).await, None).await.unwrap();
    store.put(Collection::Settings, "TELEGRAM_HASH", &json!("clear-before-key")).await.unwrap();
    store.close().await;

    let store = Mongo::open(&url(), &name, hot(&dir).await, key()).await.unwrap();
    store.put(Collection::Users, "1", &json!({ "session": "user-session-string" })).await.unwrap();
    store.put(Collection::Tasks, "2", &json!({ "args": ["-ap", "archive-password"] })).await.unwrap();
    store.put_file("rclone/1.conf", b"[remote] token = rclone-secret").await.unwrap();
    store.put(Collection::Plugins, "p", &json!({ "settings": { "KEY": "plugin-api-key" } })).await.unwrap();
    store.put(Collection::Audit, "1-0", &json!({ "target": "curl -H shell-secret" })).await.unwrap();
    assert_eq!(store.get(Collection::Users, "1").await.unwrap(), Some(json!({ "session": "user-session-string" })));
    let db = store.db.get().unwrap();
    let mut raw = Vec::new();
    for c in ["settings", "users", "tasks", "files", "plugins", "audit"] {
        let mut cursor = db.collection::<Document>(c).find(doc! {}).await.unwrap();
        while cursor.advance().await.unwrap() {
            raw.extend_from_slice(cursor.current().as_bytes());
        }
    }
    for secret in [
        "clear-before-key",
        "user-session-string",
        "archive-password",
        "rclone-secret",
        "plugin-api-key",
        "shell-secret",
    ] {
        assert!(!raw.windows(secret.len()).any(|w| w == secret.as_bytes()), "{secret} is in MongoDB clear");
    }
    let planted = doc! { "_id": "evil", "doc": { "approved": ["run:sh"], "enabled": true } };
    db.collection::<Document>("plugins").insert_one(planted).await.unwrap();
    store.close().await;

    let err = Mongo::open(&url(), &name, hot(&tempfile::tempdir().unwrap()).await, None).await.unwrap_err();
    assert!(err.to_string().contains("MASTER_KEY"), "{err}");
    let fresh = tempfile::tempdir().unwrap();
    let store = Mongo::open(&url(), &name, hot(&fresh).await, key()).await.unwrap();
    assert_eq!(store.get(Collection::Settings, "TELEGRAM_HASH").await.unwrap(), Some(json!("clear-before-key")));
    assert_eq!(store.get(Collection::Plugins, "evil").await.unwrap(), None, "a plugin planted clear is never loaded");
    store.close().await;
    store.db.get().unwrap().drop().await.unwrap();
}
