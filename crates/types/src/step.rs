//! Pipeline seams. `Step`: one processing stage with `wanted` and `run`; `Advisor`: hooks between steps and on
//! failure; `Executor`: runs a whole task from serializable data.

use async_trait::async_trait;

use crate::ids::TaskId;
use crate::provider::Uploaded;
use crate::provider::ctx::{TaskCtx, TaskError, TaskView};
use crate::task::files::FileSet;
use crate::task::lifecycle::StepId;
use crate::task::spec::TaskSpec;

#[async_trait]
pub trait Step: Send + Sync {
    fn id(&self) -> StepId;
    fn provider(&self) -> &str {
        "engine"
    }
    fn wanted(&self, task: TaskView<'_>) -> bool;
    async fn run(&self, task: TaskView<'_>, ctx: &TaskCtx, files: FileSet) -> Result<FileSet, TaskError>;
}

#[async_trait]
pub trait Advisor: Send + Sync {
    async fn after_step(&self, _task: TaskView<'_>, _step: StepId, _files: &FileSet) {}
    async fn on_failure(&self, _task: TaskView<'_>, _error: &TaskError) {}
    async fn names(&self, _task: TaskView<'_>, _files: &FileSet) -> Vec<(usize, String)> {
        Vec::new()
    }
}

#[async_trait]
pub trait Executor: Send + Sync {
    async fn execute(&self, id: TaskId, spec: TaskSpec) -> Result<Uploaded, TaskError>;
}
