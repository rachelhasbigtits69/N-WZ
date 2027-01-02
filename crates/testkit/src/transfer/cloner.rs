//! `FakeCloner`: a `Cloner` fake that accepts everything, returns its given result and counts calls.

use std::sync::atomic::{AtomicUsize, Ordering};

use async_trait::async_trait;
use rmlx_types::{Accept, CloneJob, Cloner, Destination, Provider, Source, TaskCtx, TaskError, Uploaded};

#[derive(Debug)]
pub struct FakeCloner {
    pub id: &'static str,
    pub result: Result<Uploaded, TaskError>,
    pub calls: AtomicUsize,
}

impl FakeCloner {
    #[must_use]
    pub fn new(id: &'static str, result: Result<Uploaded, TaskError>) -> Self {
        Self { id, result, calls: AtomicUsize::new(0) }
    }
}

impl Provider for FakeCloner {
    fn id(&self) -> &str {
        self.id
    }
}

#[async_trait]
impl Cloner for FakeCloner {
    fn accepts(&self, _: &Source, _: &Destination) -> Accept {
        Accept::Yes(1)
    }

    async fn copy(&self, _: &CloneJob, _: &TaskCtx) -> Result<Uploaded, TaskError> {
        self.calls.fetch_add(1, Ordering::Relaxed);
        self.result.clone()
    }
}
