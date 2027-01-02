//! `Store` over MongoDB with SQLite as cache: writes go to MongoDB first and fail if it does, under a lock that keeps
//! both in the same order. `open`, `sync`, `migrate`: connect and set up; `seed`: an empty database takes the hot copy
//! first; `rebuild`: refills the hot copy; `bounded`: time-limited writes.

mod seal;

use std::future::Future;
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use async_trait::async_trait;
use mongodb::bson::{Binary, Bson, Document, doc};
use mongodb::error::{Error, ErrorKind, WriteFailure};
use mongodb::options::ClientOptions;
use mongodb::{Client, Database, IndexModel};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::{Mutex as AsyncMutex, MutexGuard, OnceCell};
use tracing::warn;

use crate::{Collection, MasterKey, Mode, Sqlite, Store, StoreError};

const SCHEMA: u32 = 1;
const INDEXES: &[(Collection, &str)] = &[(Collection::Identities, "doc.user"), (Collection::Streams, "doc.expires")];
const WRITE_LIMIT: Duration = Duration::from_secs(10);

#[derive(Serialize, Deserialize)]
struct Entry {
    #[serde(rename = "_id")]
    key: String,
    doc: Bson,
}

#[derive(Serialize, Deserialize)]
struct StoredFile {
    #[serde(rename = "_id")]
    name: String,
    data: Binary,
    #[serde(default)]
    sealed: bool,
}

#[derive(Serialize, Deserialize)]
struct Schema {
    #[serde(rename = "_id")]
    id: String,
    version: u32,
    written_by: String,
}

#[derive(Debug)]
pub struct Mongo {
    url: String,
    name: String,
    db: OnceCell<Database>,
    synced: OnceCell<()>,
    unreachable: Mutex<String>,
    master: Option<MasterKey>,
    write: AsyncMutex<()>,
    hot: Sqlite,
}

impl Mongo {
    pub async fn open(url: &str, database: &str, hot: Sqlite, master: Option<MasterKey>) -> Result<Self, StoreError> {
        let store = Self {
            url: url.to_owned(),
            name: database.to_owned(),
            db: OnceCell::new(),
            synced: OnceCell::new(),
            unreachable: Mutex::new(String::new()),
            master,
            write: AsyncMutex::new(()),
            hot,
        };
        match store.sync().await {
            Ok(_) => Ok(store),
            Err(StoreError::Mongo(e)) if unreachable(&e) => Ok(store),
            Err(e) => Err(e),
        }
    }

    async fn sync(&self) -> Result<&Database, StoreError> {
        let synced = async {
            let db = self.db.get_or_try_init(|| self.connect()).await?;
            self.synced
                .get_or_try_init(|| async {
                    self.migrate(db).await?;
                    self.rebuild(db).await
                })
                .await?;
            Ok(db)
        };
        let result: Result<_, StoreError> = synced.await;
        if let Err(e) = &result {
            *self.unreachable.lock().unwrap_or_else(PoisonError::into_inner) = e.to_string();
        }
        result
    }

    async fn migrate(&self, db: &Database) -> Result<(), StoreError> {
        let meta = db.collection::<Schema>("meta");
        match meta.find_one(doc! { "_id": "schema" }).await? {
            Some(s) if s.version > SCHEMA => {
                let run = format!("RMLX {} or newer", s.written_by);
                Err(StoreError::SchemaTooNew { found: s.version, known: SCHEMA, run })
            }
            Some(s) if s.version == SCHEMA => Ok(()),
            found => {
                if found.is_none() {
                    self.seed(db).await?;
                }
                for &(collection, field) in INDEXES {
                    let mut keys = Document::new();
                    keys.insert(field, 1);
                    entries(db, collection).create_index(IndexModel::builder().keys(keys).build()).await?;
                }
                let schema = Schema { id: "schema".into(), version: SCHEMA, written_by: rmlx_types::VERSION.into() };
                meta.replace_one(doc! { "_id": "schema" }, schema).upsert(true).await?;
                Ok(())
            }
        }
    }

    async fn seed(&self, db: &Database) -> Result<(), StoreError> {
        for collection in Collection::ALL {
            for (key, doc) in self.hot.list(collection).await? {
                let seeded = self.write_doc(db, collection, &key, &doc).await;
                skip_refused(&format!("{}/{key}", collection.name()), seeded)?;
            }
        }
        for (name, bytes) in self.hot.stored_files().await? {
            skip_refused(&format!("files/{name}"), self.write_file(db, &name, &bytes).await)?;
        }
        Ok(())
    }

    async fn write_doc(&self, db: &Database, collection: Collection, key: &str, doc: &Value) -> Result<(), StoreError> {
        let entry = Entry { key: key.to_owned(), doc: seal::doc(self.master.as_ref(), collection, key, doc)? };
        entries(db, collection).replace_one(doc! { "_id": key }, entry).upsert(true).await?;
        Ok(())
    }

    async fn write_file(&self, db: &Database, name: &str, bytes: &[u8]) -> Result<(), StoreError> {
        let file = seal::file(self.master.as_ref(), name, bytes)?;
        files(db).replace_one(doc! { "_id": name }, file).upsert(true).await?;
        Ok(())
    }

    async fn connect(&self) -> Result<Database, StoreError> {
        let mut options = ClientOptions::parse(&self.url).await?;
        options.max_pool_size = Some(4);
        options.min_pool_size = Some(0);
        options.server_selection_timeout.get_or_insert(Duration::from_secs(5));
        Ok(Client::with_options(options)?.database(&self.name))
    }

    async fn rebuild(&self, db: &Database) -> Result<(), StoreError> {
        let master = self.master.as_ref();
        for collection in Collection::ALL {
            let mut cursor = entries(db, collection).find(doc! {}).await?;
            let (mut docs, mut clear) = (Vec::new(), Vec::new());
            while cursor.advance().await? {
                let entry = cursor.deserialize_current()?;
                let (doc, reseal) = seal::open_doc(master, collection, &entry.key, entry.doc)?;
                if reseal && collection == Collection::Plugins {
                    warn!(plugin = %entry.key, "skipping a plugin record that isn't sealed with MASTER_KEY");
                    continue;
                }
                if reseal {
                    clear.push(docs.len());
                }
                docs.push((entry.key, doc));
            }
            for i in clear {
                let (key, doc) = &docs[i];
                self.write_doc(db, collection, key, doc).await?;
            }
            self.hot.replace_all(collection, docs).await?;
        }
        let mut cursor = files(db).find(doc! {}).await?;
        while cursor.advance().await? {
            let file = cursor.deserialize_current()?;
            let name = file.name.clone();
            let (bytes, reseal) = seal::open_file(master, file)?;
            if reseal {
                self.write_file(db, &name, &bytes).await?;
            }
            self.hot.put_file(&name, &bytes).await?;
        }
        Ok(())
    }

    async fn bounded(
        &self,
        write: impl Future<Output = Result<(), StoreError>>,
    ) -> Result<MutexGuard<'_, ()>, StoreError> {
        let locked = async {
            let guard = self.write.lock().await;
            write.await?;
            Ok(guard)
        };
        tokio::time::timeout(WRITE_LIMIT, locked).await.map_err(|_| StoreError::Timeout)?
    }
}

fn unreachable(e: &Error) -> bool {
    matches!(
        *e.kind,
        ErrorKind::ServerSelection { .. }
            | ErrorKind::Io(_)
            | ErrorKind::ConnectionPoolCleared { .. }
            | ErrorKind::DnsResolve { .. }
    )
}

fn refused(e: &StoreError) -> bool {
    match e {
        StoreError::Bson(_) => true,
        StoreError::Mongo(e) => match &*e.kind {
            ErrorKind::BsonSerialization(_) => true,
            ErrorKind::Command(e) => e.code == 10334,
            ErrorKind::Write(WriteFailure::WriteError(e)) => e.code == 17420,
            _ => false,
        },
        _ => false,
    }
}

fn skip_refused(what: &str, seeded: Result<(), StoreError>) -> Result<(), StoreError> {
    match seeded {
        Err(e) if refused(&e) => {
            warn!(document = what, error = %e, "MongoDB refused this document from the hot copy; it is left out");
            Ok(())
        }
        seeded => seeded,
    }
}

fn entries(db: &Database, collection: Collection) -> mongodb::Collection<Entry> {
    db.collection(collection.name())
}

fn files(db: &Database) -> mongodb::Collection<StoredFile> {
    db.collection("files")
}

#[async_trait]
impl Store for Mongo {
    async fn get(&self, collection: Collection, key: &str) -> Result<Option<Value>, StoreError> {
        self.hot.get(collection, key).await
    }

    async fn list(&self, collection: Collection) -> Result<Vec<(String, Value)>, StoreError> {
        self.hot.list(collection).await
    }

    async fn put(&self, collection: Collection, key: &str, doc: &Value) -> Result<(), StoreError> {
        let db = self.sync().await?;
        let _write = self.bounded(self.write_doc(db, collection, key, doc)).await?;
        self.hot.put(collection, key, doc).await
    }

    async fn delete(&self, collection: Collection, key: &str) -> Result<(), StoreError> {
        let db = self.sync().await?;
        let deleted = async {
            entries(db, collection).delete_one(doc! { "_id": key }).await?;
            Ok(())
        };
        let _write = self.bounded(deleted).await?;
        self.hot.delete(collection, key).await
    }

    async fn put_file(&self, name: &str, bytes: &[u8]) -> Result<PathBuf, StoreError> {
        self.hot.cached(name)?;
        let db = self.sync().await?;
        let _write = self.bounded(self.write_file(db, name, bytes)).await?;
        self.hot.put_file(name, bytes).await
    }

    async fn file(&self, name: &str) -> Result<Option<PathBuf>, StoreError> {
        self.hot.file(name).await
    }

    async fn delete_file(&self, name: &str) -> Result<(), StoreError> {
        self.hot.cached(name)?;
        let db = self.sync().await?;
        let deleted = async {
            files(db).delete_one(doc! { "_id": name }).await?;
            Ok(())
        };
        let _write = self.bounded(deleted).await?;
        self.hot.delete_file(name).await
    }

    fn mode(&self) -> Mode {
        if self.synced.initialized() {
            Mode::Mongo
        } else {
            Mode::MongoUnreachable(self.unreachable.lock().unwrap_or_else(PoisonError::into_inner).clone())
        }
    }

    async fn ping(&self) -> Result<(), StoreError> {
        self.hot.ping().await?;
        self.sync().await?.run_command(doc! { "ping": 1 }).await?;
        Ok(())
    }

    async fn close(&self) {
        self.hot.close().await;
    }
}

#[cfg(test)]
mod tests;
