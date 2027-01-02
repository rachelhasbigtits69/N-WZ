//! Tests store startup modes: fresh data directory, database URL without MongoDB support, and recovery from MongoDB
//! after losing the local copy.

use rmlx_store::{Collection, Mode, Store, StoreError, open};
use serde_json::json;

async fn is_empty(store: &dyn Store) -> Result<bool, StoreError> {
    for c in Collection::ALL {
        if !store.list(c).await?.is_empty() {
            return Ok(false);
        }
    }
    Ok(store.file("thumbs/1.jpg").await?.is_none())
}

#[tokio::test]
async fn without_database_url_a_fresh_data_dir_starts_empty() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let store = open(&data, None, "rmlx").await.unwrap();
    assert_eq!(store.mode(), Mode::Sqlite);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&data).unwrap().permissions().mode() & 0o777, 0o700, "§21.10: data/ is 0700");
    }
    assert!(is_empty(&*store).await.unwrap());
    store.put(Collection::Settings, "k", &json!(1)).await.unwrap();
    store.put_file("thumbs/1.jpg", b"jpeg").await.unwrap();
    store.close().await;

    std::fs::remove_dir_all(&data).unwrap();
    let store = open(&data, None, "rmlx").await.unwrap();
    assert!(is_empty(&*store).await.unwrap());
    store.close().await;
}

#[cfg(not(feature = "mongo"))]
#[tokio::test]
async fn database_url_without_the_mongo_feature_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let err = open(dir.path(), Some("mongodb://localhost"), "rmlx").await.unwrap_err();
    assert!(matches!(err, StoreError::NoMongo), "{err}");
}

#[cfg(feature = "mongo")]
#[tokio::test]
async fn with_mongodb_deleting_the_hot_copy_loses_nothing() {
    let url = std::env::var("RMLX_TEST_MONGO_URL").expect("RMLX_TEST_MONGO_URL names the test MongoDB");
    let database = format!("rmlx_modes_{}", std::process::id());
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path(), Some(&url), &database).await.unwrap();
    store.put(Collection::Settings, "k", &json!(1)).await.unwrap();
    store.put_file("thumbs/1.jpg", b"jpeg").await.unwrap();
    store.close().await;

    std::fs::remove_file(dir.path().join("cache.db")).unwrap();
    std::fs::remove_dir_all(dir.path().join("files")).unwrap();
    let store = open(dir.path(), Some(&url), &database).await.unwrap();
    assert_eq!(store.get(Collection::Settings, "k").await.unwrap(), Some(json!(1)));
    let file = store.file("thumbs/1.jpg").await.unwrap().unwrap();
    assert_eq!(std::fs::read(file).unwrap(), b"jpeg");
    store.close().await;
}
