//! The `Store` trait, the SQLite hot copy, and MongoDB behind the `mongo` feature. `Store`: keyed documents per
//! `Collection` plus files; `open`, `open_sealed`: build it; `roll_back`: the database of before the last upgrade;
//! `owner_only`: locks down the data folder; `Mode`, `StoreError`.

#[cfg(feature = "mongo")]
mod mongo;
mod records;
mod seal;
mod sqlite;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use async_trait::async_trait;
use serde_json::Value;

#[cfg(feature = "mongo")]
pub use mongo::Mongo;
pub use records::*;
pub use seal::MasterKey;
pub use sqlite::{Sqlite, roll_back};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Collection {
    Settings,
    Users,
    Identities,
    Chats,
    Tasks,
    Rss,
    Streams,
    Playlists,
    Plugins,
    PmUsers,
    Audit,
    Legacy,
    PluginKv,
    Sessions,
    ApiTokens,
    StreamIndex,
    Usage,
}

impl Collection {
    pub const ALL: [Self; 17] = [
        Self::Settings,
        Self::Users,
        Self::Identities,
        Self::Chats,
        Self::Tasks,
        Self::Rss,
        Self::Streams,
        Self::Playlists,
        Self::Plugins,
        Self::PmUsers,
        Self::Audit,
        Self::Legacy,
        Self::PluginKv,
        Self::Sessions,
        Self::ApiTokens,
        Self::StreamIndex,
        Self::Usage,
    ];

    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Settings => "settings",
            Self::Users => "users",
            Self::Identities => "identities",
            Self::Chats => "chats",
            Self::Tasks => "tasks",
            Self::Rss => "rss",
            Self::Streams => "streams",
            Self::Playlists => "playlists",
            Self::Plugins => "plugins",
            Self::PmUsers => "pm_users",
            Self::Audit => "audit",
            Self::Legacy => "legacy",
            Self::PluginKv => "plugin_kv",
            Self::Sessions => "sessions",
            Self::ApiTokens => "api_tokens",
            Self::StreamIndex => "stream_index",
            Self::Usage => "usage",
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("the database has schema {found}, newer than the {known} this binary knows; run {run}")]
    SchemaTooNew { found: u32, known: u32, run: String },
    #[error("bad file name {0:?}: use relative paths without `..`")]
    FileName(String),
    #[error("DATABASE_URL is set, but this binary was built without the `mongo` feature")]
    NoMongo,
    #[error("the database is in use: stop the bot first")]
    InUse,
    #[error("the store is closed")]
    Closed,
    #[error("MASTER_KEY must be 64 hex characters (32 bytes)")]
    MasterKey,
    #[error("{0} can't be opened with this MASTER_KEY")]
    Seal(String),
    #[error("{0} is sealed: set MASTER_KEY to the key it was sealed with")]
    Sealed(String),
    #[error("MongoDB didn't finish the write in time")]
    Timeout,
    #[error(transparent)]
    Sqlite(#[from] rusqlite::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[cfg(feature = "mongo")]
    #[error(transparent)]
    Mongo(#[from] mongodb::error::Error),
    #[cfg(feature = "mongo")]
    #[error(transparent)]
    Bson(#[from] mongodb::bson::ser::Error),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mode {
    Sqlite,
    Mongo,
    MongoUnreachable(String),
}

#[async_trait]
pub trait Store: Send + Sync + std::fmt::Debug {
    async fn get(&self, collection: Collection, key: &str) -> Result<Option<Value>, StoreError>;
    async fn list(&self, collection: Collection) -> Result<Vec<(String, Value)>, StoreError>;
    async fn put(&self, collection: Collection, key: &str, doc: &Value) -> Result<(), StoreError>;
    async fn delete(&self, collection: Collection, key: &str) -> Result<(), StoreError>;
    async fn put_file(&self, name: &str, bytes: &[u8]) -> Result<PathBuf, StoreError>;
    async fn file(&self, name: &str) -> Result<Option<PathBuf>, StoreError>;
    async fn delete_file(&self, name: &str) -> Result<(), StoreError>;
    fn mode(&self) -> Mode;
    async fn ping(&self) -> Result<(), StoreError> {
        self.get(Collection::Settings, "").await.map(drop)
    }
    async fn close(&self);
}

pub async fn open(data: &Path, database_url: Option<&str>, database: &str) -> Result<Arc<dyn Store>, StoreError> {
    open_sealed(data, database_url, database, None).await
}

pub async fn open_sealed(
    data: &Path,
    database_url: Option<&str>,
    database: &str,
    master: Option<MasterKey>,
) -> Result<Arc<dyn Store>, StoreError> {
    owner_only(data)?;
    let hot = Sqlite::open(data.join("cache.db")).await?;
    match database_url {
        None => Ok(Arc::new(hot)),
        #[cfg(feature = "mongo")]
        Some(url) => Ok(Arc::new(Mongo::open(url, database, hot, master).await?)),
        #[cfg(not(feature = "mongo"))]
        Some(_) => {
            let _ = (database, master);
            hot.close().await;
            Err(StoreError::NoMongo)
        }
    }
}

fn owner_only(data: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(data)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(data, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}
