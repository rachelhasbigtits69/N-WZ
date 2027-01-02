//! Server-side copying. `Cloner`: `accepts` and `copy` without download or upload; `CloneJob`: the task with its
//! borrowed authority.

use async_trait::async_trait;

use crate::ids::UserId;
use crate::provider::ctx::{TaskCtx, TaskError};
use crate::provider::download::Authority;
use crate::provider::upload::Uploaded;
use crate::provider::{Accept, Provider};
use crate::schema::Role;
use crate::task::options::TaskOptions;
use crate::task::spec::{Destination, Origin, Source, TaskSpec};

#[derive(Debug, Clone, PartialEq)]
pub struct CloneJob {
    pub source: Source,
    pub dest: Destination,
    pub opts: TaskOptions,
    pub origin: Origin,
    pub owner: UserId,
    pub role: Role,
    pub authority: Authority,
}

impl CloneJob {
    #[must_use]
    pub fn new(spec: &TaskSpec, role: Role, authority: Authority) -> Self {
        Self {
            source: spec.source.clone(),
            dest: spec.dest.clone(),
            opts: spec.opts.clone(),
            origin: spec.origin.clone(),
            owner: spec.owner,
            role,
            authority,
        }
    }
}

#[async_trait]
pub trait Cloner: Provider {
    fn accepts(&self, source: &Source, dest: &Destination) -> Accept;
    async fn copy(&self, job: &CloneJob, ctx: &TaskCtx) -> Result<Uploaded, TaskError>;
}
