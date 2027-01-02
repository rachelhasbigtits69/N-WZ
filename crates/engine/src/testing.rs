//! A store wrapper that misbehaves on cue for tests: `Faulty::hold` delays the next write to a collection until
//! notified; `reads`: how many documents and lists were read.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use rmlx_store::{Collection, Mode, Store, StoreError};
use serde_json::Value;
use tokio::sync::Notify;

#[derive(Debug)]
pub struct Faulty {
    pub inner: Arc<dyn Store>,
    pub hold: Mutex<Option<(Collection, Arc<Notify>)>>,
    pub fail_deletes: bool,
    pub reads: AtomicUsize,
}

impl Faulty {
    pub fn new(inner: Arc<dyn Store>) -> Self {
        Self { inner, hold: Mutex::default(), fail_deletes: false, reads: AtomicUsize::default() }
    }

    pub fn hold(&self, collection: Collection) -> Arc<Notify> {
        let release = Arc::new(Notify::new());
        *self.hold.lock().unwrap() = Some((collection, Arc::clone(&release)));
        release
    }
}

#[async_trait]
impl Store for Faulty {
    async fn get(&self, c: Collection, k: &str) -> Result<Option<Value>, StoreError> {
        self.reads.fetch_add(1, SeqCst);
        self.inner.get(c, k).await
    }
    async fn list(&self, c: Collection) -> Result<Vec<(String, Value)>, StoreError> {
        self.reads.fetch_add(1, SeqCst);
        self.inner.list(c).await
    }
    async fn put(&self, c: Collection, k: &str, doc: &Value) -> Result<(), StoreError> {
        let held = {
            let mut hold = self.hold.lock().unwrap();
            if hold.as_ref().is_some_and(|(held, _)| *held == c) { hold.take() } else { None }
        };
        self.inner.put(c, k, doc).await?;
        if let Some((_, release)) = held {
            release.notified().await;
        }
        Ok(())
    }
    async fn delete(&self, c: Collection, k: &str) -> Result<(), StoreError> {
        if self.fail_deletes {
            return Err(StoreError::Closed);
        }
        self.inner.delete(c, k).await
    }
    async fn put_file(&self, n: &str, b: &[u8]) -> Result<PathBuf, StoreError> {
        self.inner.put_file(n, b).await
    }
    async fn file(&self, n: &str) -> Result<Option<PathBuf>, StoreError> {
        self.inner.file(n).await
    }
    async fn delete_file(&self, n: &str) -> Result<(), StoreError> {
        self.inner.delete_file(n).await
    }
    fn mode(&self) -> Mode {
        self.inner.mode()
    }
    async fn close(&self) {
        self.inner.close().await;
    }
}
