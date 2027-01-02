//! Recorded-answer `Transport` for the Seedr tests. `Fake`: each `post` pops the next answer, null being a request that
//! failed, and records a `Call`; `calls`: the record, oldest first.

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use serde_json::Value;

use crate::client::{Endpoint, Failure, Transport};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Call {
    pub endpoint: Endpoint,
    pub query: Vec<(String, String)>,
    pub form: Vec<(String, String)>,
}

#[derive(Debug)]
pub(crate) struct Fake {
    answers: Mutex<Vec<Value>>,
    calls: Mutex<Vec<Call>>,
}

impl Fake {
    pub(crate) fn new(answers: Vec<Value>) -> Arc<Self> {
        Arc::new(Self { answers: Mutex::new(answers), calls: Mutex::new(Vec::new()) })
    }

    pub(crate) fn calls(&self) -> Vec<Call> {
        self.calls.lock().map(|calls| calls.clone()).unwrap_or_default()
    }
}

#[async_trait]
impl Transport for Fake {
    async fn post(&self, endpoint: Endpoint, query: &[(&str, &str)], form: &[(&str, &str)]) -> Result<Value, Failure> {
        if let Ok(mut calls) = self.calls.lock() {
            calls.push(Call { endpoint, query: owned(query), form: owned(form) });
        }
        let answer = self.answers.lock().ok().and_then(|mut answers| (!answers.is_empty()).then(|| answers.remove(0)));
        answer.filter(|answer| !answer.is_null()).ok_or_else(|| Failure("no recorded answer".into()))
    }
}

fn owned(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs.iter().map(|(key, value)| ((*key).to_owned(), (*value).to_owned())).collect()
}
