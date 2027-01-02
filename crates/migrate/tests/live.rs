//! Tests, against a real MongoDB, that fixtures import as from files and that imported documents are sealed.

#![cfg(feature = "mongo")]

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use bson::{Bson, Document, doc};
use rmlx_migrate::{Job, Wzmlx, import, partition};

const BOT: &str = "7000000001";

#[cfg(test)]
mod support {
    use super::*;

    pub fn fixture(name: &str) -> String {
        std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name)).unwrap()
    }

    pub async fn load(url: &str, text: &str) {
        let db = mongodb::Client::with_uri_str(url).await.unwrap().database("wzmlx");
        db.drop().await.unwrap();
        let Bson::Document(dump) = Bson::try_from(serde_json::from_str::<serde_json::Value>(text).unwrap()).unwrap()
        else {
            panic!()
        };
        for (name, docs) in dump {
            let docs: Vec<Document> =
                docs.as_array().unwrap().iter().map(|d| d.as_document().unwrap().clone()).collect();
            db.collection::<Document>(&name).insert_many(docs).await.unwrap();
        }
    }

    pub async fn raw(url: &str, database: &str, collection: &str) -> Vec<u8> {
        let db = mongodb::Client::with_uri_str(url).await.unwrap().database(database);
        let mut cursor = db.collection::<Document>(collection).find(doc! {}).await.unwrap();
        let mut raw = Vec::new();
        while cursor.advance().await.unwrap() {
            raw.extend_from_slice(cursor.current().as_bytes());
        }
        raw
    }
}

use support::{fixture, load, raw};

#[tokio::test]
async fn mongodb_imports_as_the_fixture_does_and_seals_what_it_writes() {
    let url = std::env::var("RMLX_TEST_MONGO_URL").expect("RMLX_TEST_MONGO_URL names the test MongoDB");
    let env = HashMap::new();
    let job = Job { bot: BOT, toml: None, env: &env, force: false };
    let ids = [partition(BOT), BOT.to_owned()];
    for name in ["wzmlx-partitioned.json", "wzmlx-bot-id.json"] {
        let text = fixture(name);
        load(&url, &text).await;
        let from_mongo = Wzmlx::from_mongo(&url, &ids).await.unwrap();
        let dir = tempfile::tempdir().unwrap();
        let store = rmlx_store::open(dir.path(), None, "rmlx").await.unwrap();
        let expected = import(&Wzmlx::from_fixture(&text).unwrap(), store, &job).await.unwrap().unwrap();

        let database = format!("rmlx_migrate_live_{}", std::process::id());
        let key = rmlx_store::MasterKey::parse(&"cd".repeat(32)).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let store = rmlx_store::open_sealed(dir.path(), Some(&url), &database, Some(key)).await.unwrap();
        let imported = import(&from_mongo, Arc::clone(&store), &job).await.unwrap().unwrap();
        assert_eq!(imported.report.to_string(), expected.report.to_string(), "{name}");
        assert_eq!(imported.config_toml, expected.config_toml, "{name}");
        store.close().await;
        for (collection, clear) in [("users", "bv*+ba"), ("legacy", "hunter2"), ("settings", "Fixture")] {
            let raw = raw(&url, &database, collection).await;
            assert!(!raw.is_empty(), "{name}: {collection} is empty");
            assert!(
                !raw.windows(clear.len()).any(|w| w == clear.as_bytes()),
                "{name}: {clear} is clear in {collection}"
            );
        }
        let client = mongodb::Client::with_uri_str(&url).await.unwrap();
        client.database(&database).drop().await.unwrap();
        client.database("wzmlx").drop().await.unwrap();
    }
}
