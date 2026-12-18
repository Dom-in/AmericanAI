//! Projects, task creation and editing, dependency edits, subtasks and queries.

#[path = "../common/mod.rs"]
mod common;

use aai_core::id::{CompanyId, EmployeeId, ProjectId, TaskId};
use aai_core::{CoreError, EventKind};
use aai_tasks::{
    NewProject, NewTask, Priority, ProjectPatch, ProjectStatus, ReasonSource, TaskError,
    TaskFilter, TaskPatch, TaskSpec, TaskStatus, Transition,
};
use chrono::{Duration, Utc};
use common::{Fx, passing};

mod creation;
mod dependencies;
mod edits;
mod projects;
