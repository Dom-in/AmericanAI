//! Status history, actors, time tracking, single-task progress and pauses.

#[path = "../common/mod.rs"]
mod common;

use aai_core::EventKind;
use aai_core::id::{EmployeeId, TaskId};
use aai_tasks::{
    Actor, FailureCategory, FailureInfo, NewProject, NewTask, Origin, PauseScope, ProjectStatus,
    TaskError, TaskProgressBasis, TaskResult, TaskStatus, Transition,
};
use chrono::Duration;
use common::{Fx, evidence, passing};

mod history;
mod origins;
mod pause;
mod time;
