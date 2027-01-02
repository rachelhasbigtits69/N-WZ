//! The default SQLite `Store` and file cache. `Sqlite`: one thread owns the connection and runs jobs in order; `open`,
//! `migrate`: open and upgrade the database, refusing a newer schema and first keeping a copy as `cache.db.bak`;
//! `roll_back`: puts that copy back for an older program; `write_atomic`: safe file writes. Migrations are forward-only:
//! append, never edit a released one.

use std::fs;
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};
use std::sync::mpsc;
use std::thread;

use async_trait::async_trait;
use rusqlite::{Connection, OptionalExtension};
use serde_json::Value;
use tokio::sync::oneshot;

use crate::{Collection, Mode, Store, StoreError};

const MIGRATIONS: &[&str] = &[
    "
CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL) STRICT, WITHOUT ROWID;
CREATE TABLE settings (key TEXT PRIMARY KEY, doc TEXT NOT NULL) STRICT, WITHOUT ROWID;
CREATE TABLE users (key TEXT PRIMARY KEY, doc TEXT NOT NULL) STRICT, WITHOUT ROWID;
CREATE TABLE identities (key TEXT PRIMARY KEY, doc TEXT NOT NULL) STRICT, WITHOUT ROWID;
CREATE TABLE chats (key TEXT PRIMARY KEY, doc TEXT NOT NULL) STRICT, WITHOUT ROWID;
CREATE TABLE tasks (key TEXT PRIMARY KEY, doc TEXT NOT NULL) STRICT, WITHOUT ROWID;
CREATE TABLE rss (key TEXT PRIMARY KEY, doc TEXT NOT NULL) STRICT, WITHOUT ROWID;
CREATE TABLE streams (key TEXT PRIMARY KEY, doc TEXT NOT NULL) STRICT, WITHOUT ROWID;
CREATE TABLE playlists (key TEXT PRIMARY KEY, doc TEXT NOT NULL) STRICT, WITHOUT ROWID;
CREATE TABLE plugins (key TEXT PRIMARY KEY, doc TEXT NOT NULL) STRICT, WITHOUT ROWID;
CREATE TABLE pm_users (key TEXT PRIMARY KEY, doc TEXT NOT NULL) STRICT, WITHOUT ROWID;
",
    "
CREATE TABLE audit (key TEXT PRIMARY KEY, doc TEXT NOT NULL) STRICT, WITHOUT ROWID;
CREATE TABLE legacy (key TEXT PRIMARY KEY, doc TEXT NOT NULL) STRICT, WITHOUT ROWID;
",
    "
CREATE TABLE plugin_kv (key TEXT PRIMARY KEY, doc TEXT NOT NULL) STRICT, WITHOUT ROWID;
",
    "
CREATE TABLE sessions (key TEXT PRIMARY KEY, doc TEXT NOT NULL) STRICT, WITHOUT ROWID;
CREATE TABLE api_tokens (key TEXT PRIMARY KEY, doc TEXT NOT NULL) STRICT, WITHOUT ROWID;
CREATE TABLE stream_index (key TEXT PRIMARY KEY, doc TEXT NOT NULL) STRICT, WITHOUT ROWID;
",
    "CREATE TABLE usage (key TEXT PRIMARY KEY, doc TEXT NOT NULL) STRICT, WITHOUT ROWID;",
];

type Job = Box<dyn FnOnce(&mut Connection) + Send>;

enum Msg {
    Job(Job),
    Close(oneshot::Sender<()>),
}

#[derive(Debug)]
pub struct Sqlite {
    jobs: mpsc::Sender<Msg>,
    files: PathBuf,
}

impl Sqlite {
    pub async fn open(path: impl Into<PathBuf>) -> Result<Self, StoreError> {
        let path = path.into();
        let files = path.with_file_name("files");
        let (jobs, rx) = mpsc::channel();
        let (ready, opened) = oneshot::channel();
        thread::Builder::new().name("rmlx-store".into()).spawn(move || serve(&path, &rx, ready))?;
        opened.await.map_err(|_| StoreError::Closed)??;
        Ok(Self { jobs, files })
    }

    async fn call<R: Send + 'static>(
        &self,
        f: impl FnOnce(&mut Connection) -> Result<R, StoreError> + Send + 'static,
    ) -> Result<R, StoreError> {
        let (tx, rx) = oneshot::channel();
        let job = Box::new(move |conn: &mut Connection| {
            tx.send(f(conn)).ok();
        });
        self.jobs.send(Msg::Job(job)).map_err(|_| StoreError::Closed)?;
        rx.await.map_err(|_| StoreError::Closed)?
    }

    #[cfg(feature = "mongo")]
    pub(crate) async fn replace_all(
        &self,
        collection: Collection,
        docs: Vec<(String, Value)>,
    ) -> Result<(), StoreError> {
        self.call(move |conn| {
            let tx = conn.transaction()?;
            tx.execute(&format!("DELETE FROM {}", collection.name()), [])?;
            let sql = format!("INSERT INTO {} (key, doc) VALUES (?1, ?2)", collection.name());
            let mut insert = tx.prepare_cached(&sql)?;
            for (key, doc) in docs {
                insert.execute([key, doc.to_string()])?;
            }
            drop(insert);
            tx.commit()?;
            Ok(())
        })
        .await
    }

    #[cfg(feature = "mongo")]
    pub(crate) async fn stored_files(&self) -> Result<Vec<(String, Vec<u8>)>, StoreError> {
        let root = self.files.clone();
        self.call(move |_| {
            let (mut found, mut dirs) = (Vec::new(), vec![root.clone()]);
            while let Some(dir) = dirs.pop() {
                let entries = match fs::read_dir(&dir) {
                    Err(e) if e.kind() == ErrorKind::NotFound => continue,
                    entries => entries?,
                };
                for entry in entries {
                    let path = entry?.path();
                    if path.is_dir() {
                        dirs.push(path);
                        continue;
                    }
                    let rel = path.strip_prefix(&root).unwrap_or(&path);
                    let name: Vec<_> = rel.components().map(|c| c.as_os_str().to_string_lossy()).collect();
                    found.push((name.join("/"), fs::read(&path)?));
                }
            }
            Ok(found)
        })
        .await
    }

    pub(crate) fn cached(&self, name: &str) -> Result<PathBuf, StoreError> {
        let rel = Path::new(name);
        if name.is_empty() || !rel.components().all(|c| matches!(c, Component::Normal(_))) {
            return Err(StoreError::FileName(name.to_owned()));
        }
        Ok(self.files.join(rel))
    }
}

fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let mut part = path.as_os_str().to_owned();
    part.push(".part");
    fs::write(&part, bytes)?;
    fs::rename(&part, path)
}

fn serve(path: &Path, rx: &mpsc::Receiver<Msg>, ready: oneshot::Sender<Result<(), StoreError>>) {
    let mut conn = match connect(path) {
        Ok(conn) => conn,
        Err(e) => {
            ready.send(Err(e)).ok();
            return;
        }
    };
    if ready.send(Ok(())).is_err() {
        return;
    }
    while let Ok(msg) = rx.recv() {
        match msg {
            Msg::Job(job) => job(&mut conn),
            Msg::Close(done) => {
                drop(conn);
                done.send(()).ok();
                return;
            }
        }
    }
}

fn connect(path: &Path) -> Result<Connection, StoreError> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let mut conn = Connection::open(path)?;
    conn.pragma_update_and_check(None, "journal_mode", "WAL", |r| r.get::<_, String>(0))?;
    migrate(&mut conn, path)?;
    Ok(conn)
}

fn beside(path: &Path, end: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(end);
    name.into()
}

fn remove(path: &Path) -> std::io::Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() != ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

pub fn roll_back(data: &Path, too_new: impl Fn(&str) -> bool) -> Result<bool, StoreError> {
    let path = data.join("cache.db");
    let (bak, aside) = (beside(&path, ".bak"), beside(&path, ".new"));
    if !path.is_file() || !bak.is_file() {
        return Ok(false);
    }
    let conn = Connection::open(&path)?;
    let by: String = conn.query_row("SELECT value FROM meta WHERE key = 'written_by'", [], |r| r.get(0))?;
    conn.close().map_err(|(_, e)| e)?;
    if beside(&path, "-wal").exists() {
        return Err(StoreError::InUse);
    }
    if !too_new(&by) {
        return Ok(false);
    }
    remove(&aside)?;
    fs::rename(&path, &aside)?;
    if let Err(e) = fs::rename(&bak, &path) {
        fs::rename(&aside, &path)?;
        return Err(e.into());
    }
    Ok(true)
}

fn migrate(conn: &mut Connection, path: &Path) -> Result<(), StoreError> {
    let found: u32 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
    let known = MIGRATIONS.len() as u32;
    if found > known {
        let by: Option<String> =
            conn.query_row("SELECT value FROM meta WHERE key = 'written_by'", [], |r| r.get(0)).ok();
        let run = by.map_or_else(|| "a newer RMLX".to_owned(), |v| format!("RMLX {v} or newer"));
        return Err(StoreError::SchemaTooNew { found, known, run });
    }
    if (1..known).contains(&found) {
        let (bak, part) = (beside(path, ".bak"), beside(path, ".part"));
        remove(&part)?;
        conn.execute("VACUUM INTO ?1", [part.to_string_lossy()])?;
        fs::rename(&part, &bak)?;
    }
    for (version, sql) in (1u32..).zip(MIGRATIONS).skip(found as usize) {
        let tx = conn.transaction()?;
        tx.execute_batch(sql)?;
        tx.execute("INSERT OR REPLACE INTO meta (key, value) VALUES ('written_by', ?1)", [rmlx_types::VERSION])?;
        tx.pragma_update(None, "user_version", version)?;
        tx.commit()?;
    }
    Ok(())
}

#[async_trait]
impl Store for Sqlite {
    async fn get(&self, collection: Collection, key: &str) -> Result<Option<Value>, StoreError> {
        let key = key.to_owned();
        self.call(move |conn| {
            let sql = format!("SELECT doc FROM {} WHERE key = ?1", collection.name());
            let doc: Option<String> = conn.prepare_cached(&sql)?.query_row([key], |r| r.get(0)).optional()?;
            Ok(doc.map(|d| serde_json::from_str(&d)).transpose()?)
        })
        .await
    }

    async fn list(&self, collection: Collection) -> Result<Vec<(String, Value)>, StoreError> {
        self.call(move |conn| {
            let sql = format!("SELECT key, doc FROM {} ORDER BY key", collection.name());
            let mut stmt = conn.prepare_cached(&sql)?;
            let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
            rows.map(|row| {
                let (key, doc) = row?;
                Ok((key, serde_json::from_str(&doc)?))
            })
            .collect()
        })
        .await
    }

    async fn put(&self, collection: Collection, key: &str, doc: &Value) -> Result<(), StoreError> {
        let (key, doc) = (key.to_owned(), doc.to_string());
        self.call(move |conn| {
            let sql = format!("INSERT OR REPLACE INTO {} (key, doc) VALUES (?1, ?2)", collection.name());
            conn.prepare_cached(&sql)?.execute([key, doc])?;
            Ok(())
        })
        .await
    }

    async fn delete(&self, collection: Collection, key: &str) -> Result<(), StoreError> {
        let key = key.to_owned();
        self.call(move |conn| {
            let sql = format!("DELETE FROM {} WHERE key = ?1", collection.name());
            conn.prepare_cached(&sql)?.execute([key])?;
            Ok(())
        })
        .await
    }

    async fn put_file(&self, name: &str, bytes: &[u8]) -> Result<PathBuf, StoreError> {
        let (path, bytes) = (self.cached(name)?, bytes.to_vec());
        self.call(move |_| {
            write_atomic(&path, &bytes)?;
            Ok(path)
        })
        .await
    }

    async fn file(&self, name: &str) -> Result<Option<PathBuf>, StoreError> {
        let path = self.cached(name)?;
        self.call(move |_| Ok(path.is_file().then_some(path))).await
    }

    async fn delete_file(&self, name: &str) -> Result<(), StoreError> {
        let path = self.cached(name)?;
        self.call(move |_| match fs::remove_file(&path) {
            Err(e) if e.kind() != ErrorKind::NotFound => Err(e.into()),
            _ => Ok(()),
        })
        .await
    }

    fn mode(&self) -> Mode {
        Mode::Sqlite
    }

    async fn close(&self) {
        let (done, closed) = oneshot::channel();
        if self.jobs.send(Msg::Close(done)).is_ok() {
            closed.await.ok();
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[tokio::test]
    async fn reopen_keeps_data() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("data/cache.db");
        let db = Sqlite::open(&path).await.unwrap();
        for c in Collection::ALL {
            db.put(c, "a", &json!({ "in": c.name() })).await.unwrap();
            db.put(c, "b", &json!(1)).await.unwrap();
        }
        db.delete(Collection::Users, "b").await.unwrap();
        db.ping().await.unwrap();
        db.close().await;
        assert!(matches!(db.get(Collection::Users, "a").await, Err(StoreError::Closed)));
        assert!(matches!(db.ping().await, Err(StoreError::Closed)));

        let db = Sqlite::open(&path).await.unwrap();
        for c in Collection::ALL {
            assert_eq!(db.get(c, "a").await.unwrap(), Some(json!({ "in": c.name() })));
        }
        let users = db.list(Collection::Users).await.unwrap();
        assert_eq!(users, [("a".to_owned(), json!({ "in": "users" }))]);
        assert_eq!(db.get(Collection::Settings, "missing").await.unwrap(), None);
        db.close().await;
    }

    #[tokio::test]
    async fn stored_file_round_trips_through_the_cache() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cache.db");
        let db = Sqlite::open(&path).await.unwrap();
        let cached = db.put_file("rclone/1.conf", b"[remote]").await.unwrap();
        assert_eq!(cached, dir.path().join("files/rclone/1.conf"));
        assert!(matches!(db.put_file("../escape", b"").await, Err(StoreError::FileName(_))));
        db.close().await;

        let db = Sqlite::open(&path).await.unwrap();
        let cached = db.file("rclone/1.conf").await.unwrap().unwrap();
        assert_eq!(std::fs::read(cached).unwrap(), b"[remote]");
        db.delete_file("rclone/1.conf").await.unwrap();
        assert_eq!(db.file("rclone/1.conf").await.unwrap(), None);
        db.close().await;
    }

    #[tokio::test]
    async fn an_upgrade_keeps_a_copy_that_a_rollback_puts_back() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cache.db");
        let old = Connection::open(&path).unwrap();
        old.execute_batch(MIGRATIONS[0]).unwrap();
        old.execute_batch("INSERT INTO meta VALUES ('written_by', '0.1.0'); INSERT INTO users VALUES ('a', '1')")
            .unwrap();
        old.pragma_update(None, "user_version", 1).unwrap();
        drop(old);

        let db = Sqlite::open(&path).await.unwrap();
        db.put(Collection::Users, "a", &json!(2)).await.unwrap();
        assert!(matches!(roll_back(dir.path(), |_| true), Err(StoreError::InUse)), "the bot still runs");
        db.close().await;
        assert!(!roll_back(dir.path(), |by| by != rmlx_types::VERSION).unwrap(), "the older program can read it");
        assert!(roll_back(dir.path(), |by| by == rmlx_types::VERSION).unwrap());

        let back = Connection::open(&path).unwrap();
        let (schema, doc): (u32, String) = back
            .query_row("SELECT user_version, doc FROM pragma_user_version, users", [], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap();
        assert_eq!((schema, doc.as_str()), (1, "1"));
        assert!(dir.path().join("cache.db.new").is_file(), "what the newer program wrote is kept");
        assert!(!roll_back(dir.path(), |_| true).unwrap(), "there is no second copy");
    }

    #[tokio::test]
    async fn newer_schema_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cache.db");
        Sqlite::open(&path).await.unwrap().close().await;
        Connection::open(&path).unwrap().pragma_update(None, "user_version", 99).unwrap();

        let err = Sqlite::open(&path).await.unwrap_err();
        let known = MIGRATIONS.len();
        let version = rmlx_types::VERSION;
        assert_eq!(
            err.to_string(),
            format!(
                "the database has schema 99, newer than the {known} this binary knows; run RMLX {version} or newer"
            )
        );
    }
}
