//! Board moves and ordering, custom columns, claims, links, completion
//! reports and dependency overrides.

#[path = "../common/mod.rs"]
mod common;

use aai_core::id::{EmployeeId, TaskId};
use aai_core::{CoreError, EventBus, EventKind};
use aai_storage::Db;
use aai_tasks::repo::TaskRepo;
use aai_tasks::{
    Actor, AuthorityView, ColumnKey, CompletionReport, CustomStatusId, CustomStatusPatch, LinkKind,
    MoveOutcome, MoveRefusalKind, NewCustomStatus, NewLink, NewTask, PauseScope, Placement,
    SortKey, TaskError, TaskFilter, TaskResult, TaskService, TaskSort, TaskStatus, TestResults,
};
use common::{Fx, evidence, passing};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

fn core(status: TaskStatus) -> ColumnKey {
    ColumnKey::Core(status)
}

async fn owner_move(fx: &Fx, task: TaskId, to: ColumnKey) -> MoveOutcome {
    fx.svc.move_task(task, to, Actor::Owner).await.unwrap()
}

mod claims;
mod columns;
mod links;
mod moves;
mod overrides;
mod record_authority;
