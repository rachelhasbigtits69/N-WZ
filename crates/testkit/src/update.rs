//! `FakeUpdater`: scripted `Updater` that counts checks and records installed versions.

use std::sync::{Mutex, PoisonError};

use async_trait::async_trait;
use rmlx_types::{Check, UpdateError, Updater};

#[derive(Debug)]
pub struct FakeUpdater {
    answer: Check,
    checks: Mutex<usize>,
    installed: Mutex<Vec<String>>,
}

impl FakeUpdater {
    #[must_use]
    pub fn new(answer: Check) -> Self {
        Self { answer, checks: Mutex::new(0), installed: Mutex::new(Vec::new()) }
    }

    pub fn checks(&self) -> usize {
        *self.checks.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn installed(&self) -> Vec<String> {
        self.installed.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }
}

#[async_trait]
impl Updater for FakeUpdater {
    async fn check(&self) -> Result<Check, UpdateError> {
        *self.checks.lock().unwrap_or_else(PoisonError::into_inner) += 1;
        Ok(self.answer.clone())
    }

    async fn install(&self, version: &str) -> Result<(), UpdateError> {
        self.installed.lock().unwrap_or_else(PoisonError::into_inner).push(version.into());
        Ok(())
    }
}
