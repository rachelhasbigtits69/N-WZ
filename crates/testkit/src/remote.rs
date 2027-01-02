//! Fakes of the remote seams. `FakeRemote`: records deletes; `FakeAccount`: fixed details, empty storage;
//! `FakeSeedrLinks`: reports progress lines, then returns links.

use std::sync::Mutex;
use std::sync::PoisonError;

use async_trait::async_trait;
use rmlx_types::{
    Account, Count, Entry, EntryKind, Link, Provider, Remote, RemoteQuery, RemoteRef, Role, SeedrLinks, Settings,
    TaskCtx, TaskError,
};

#[derive(Debug)]
pub struct FakeRemote {
    pub count: Count,
    pub entries: Vec<Entry>,
    pub deleted: Mutex<Vec<RemoteRef>>,
}

impl Provider for FakeRemote {
    fn id(&self) -> &str {
        "fake-remote"
    }
}

#[async_trait]
impl Remote for FakeRemote {
    fn accepts(&self, _: &RemoteRef) -> bool {
        true
    }

    async fn count(&self, _: &RemoteRef, _: &TaskCtx) -> Result<Count, TaskError> {
        Ok(self.count.clone())
    }

    async fn delete(&self, target: &RemoteRef, _: &TaskCtx) -> Result<(), TaskError> {
        self.deleted.lock().unwrap_or_else(PoisonError::into_inner).push(target.clone());
        Ok(())
    }

    async fn search(&self, _: &RemoteQuery, _: &TaskCtx) -> Result<Vec<Entry>, TaskError> {
        Ok(self.entries.clone())
    }

    async fn browse(&self, _: &RemoteRef, _: EntryKind, _: Role, _: &TaskCtx) -> Result<Vec<Entry>, TaskError> {
        Ok(self.entries.clone())
    }
}

#[derive(Debug)]
pub struct FakeAccount {
    pub details: Vec<(String, String)>,
    pub cleared: (u32, u32),
}

impl Provider for FakeAccount {
    fn id(&self) -> &str {
        "fake-account"
    }
}

#[async_trait]
impl Account for FakeAccount {
    async fn details(&self, _: &dyn Settings) -> Result<Vec<(String, String)>, TaskError> {
        Ok(self.details.clone())
    }

    async fn clear(&self, _: &dyn Settings) -> Result<(u32, u32), TaskError> {
        Ok(self.cleared)
    }
}

#[derive(Debug)]
pub struct FakeSeedrLinks {
    pub lines: Vec<String>,
    pub links: Vec<Link>,
}

#[async_trait]
impl SeedrLinks for FakeSeedrLinks {
    async fn links(
        &self,
        _: &str,
        _: &dyn Settings,
        progress: &(dyn Fn(String) + Send + Sync),
    ) -> Result<Vec<Link>, TaskError> {
        for line in &self.lines {
            progress(line.clone());
        }
        Ok(self.links.clone())
    }
}
