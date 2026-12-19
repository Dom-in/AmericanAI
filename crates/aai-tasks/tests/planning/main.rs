//! Milestones and the roadmap, search, filters and saved views, reporting,
//! and the task timeline.

#[path = "../common/mod.rs"]
mod common;

use aai_core::id::{EmployeeId, TaskId};
use aai_core::{Event, EventKind};
use aai_tasks::{
    Actor, FailureCategory, FailureInfo, MilestonePatch, MilestoneStatus, NewMilestone, NewProject,
    NewSavedView, NewTask, Priority, ProgressBasis, ProjectStatus, ReportRange, SavedViewPatch,
    SearchBackend, SortKey, TaskCategory, TaskError, TaskFilter, TaskPatch, TaskSort, TaskStatus,
    TimelineSource, Transition, ViewLayout,
};
use chrono::Duration;
use common::{Fx, passing};
use serde_json::json;

async fn active_project(fx: &Fx, name: &str) -> aai_tasks::Project {
    fx.svc
        .create_project(NewProject {
            status: Some(ProjectStatus::Active),
            ..NewProject::new(fx.company, name)
        })
        .await
        .unwrap()
}

fn titles(tasks: &[aai_tasks::Task]) -> Vec<&str> {
    tasks.iter().map(|t| t.title.as_str()).collect()
}

mod milestones;
mod reporting;
mod roadmap;
mod search;
mod timeline;
mod views;
