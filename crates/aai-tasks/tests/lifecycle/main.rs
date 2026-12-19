//! Status transitions, dependency gating, readiness propagation and the evidence gate.

#[path = "../common/mod.rs"]
mod common;

use aai_core::id::TaskId;
use aai_core::{CoreError, EventKind};
use aai_tasks::{
    CriterionProblem, FailureCategory, FailureInfo, ReasonSource, TaskError, TaskResult,
    TaskStatus, TestResults, Transition,
};
use common::{Fx, evidence, passing};

mod completion;
mod failure;
mod transitions;

impl Fx {
    /// Finish a task and return the ids of dependents that became Ready.
    async fn finish_outcome(&self, id: TaskId, who: aai_core::id::EmployeeId) -> Vec<TaskId> {
        self.start(id, who).await;
        self.svc
            .complete(id, TaskResult::default())
            .await
            .unwrap()
            .affected(TaskStatus::Ready)
    }
}
