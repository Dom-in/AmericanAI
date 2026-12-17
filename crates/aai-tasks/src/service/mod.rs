//! [`TaskService`]: the validated, event-publishing API over projects and tasks.
//!
//! Split by responsibility:
//! * `projects` – project CRUD and status.
//! * `tasks` – task creation, edits, queries, assignment and dependency edits.
//! * `transitions` – status changes, their gates and their knock-on effects.

mod projects;
mod snapshot;
mod tasks;
mod transitions;

pub use projects::{NewProject, ProjectPatch};
pub use tasks::{NewTask, TaskDetail, TaskNode, TaskPatch};
pub use transitions::{StatusChange, Transition, TransitionOutcome};

pub(crate) use snapshot::Snapshot;

use crate::error::TaskError;
use crate::model::{Project, Task};
use crate::repo::{DependencyRepo, ProjectRepo, RefRepo, TaskFilter, TaskRepo};
use aai_core::id::{CompanyId, ProjectId, TaskId};
use aai_core::{Event, EventBus, EventKind};
use aai_storage::Db;
use chrono::{DateTime, SubsecRound, Utc};
use std::sync::Arc;
use tokio::sync::Mutex;

/// The project and task engine. Cheap to clone; all clones share state.
#[derive(Clone)]
pub struct TaskService {
    inner: Arc<Inner>,
}

struct Inner {
    bus: EventBus,
    projects: ProjectRepo,
    tasks: TaskRepo,
    deps: DependencyRepo,
    refs: RefRepo,
    /// Serialises mutations. Every rule here is "read, validate, write, then
    /// adjust related tasks"; interleaving two of those could e.g. start a task
    /// whose dependency is being failed at the same moment.
    write_lock: Mutex<()>,
}

impl TaskService {
    pub fn new(db: Db, bus: EventBus) -> Self {
        let pool = db.pool().clone();
        Self {
            inner: Arc::new(Inner {
                bus,
                projects: ProjectRepo::new(pool.clone()),
                tasks: TaskRepo::new(pool.clone()),
                deps: DependencyRepo::new(pool.clone()),
                refs: RefRepo::new(pool),
                write_lock: Mutex::new(()),
            }),
        }
    }

    pub(crate) fn projects(&self) -> &ProjectRepo {
        &self.inner.projects
    }

    pub(crate) fn tasks(&self) -> &TaskRepo {
        &self.inner.tasks
    }

    pub(crate) fn deps(&self) -> &DependencyRepo {
        &self.inner.deps
    }

    pub(crate) fn refs(&self) -> &RefRepo {
        &self.inner.refs
    }

    pub(crate) async fn lock(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.inner.write_lock.lock().await
    }

    pub(crate) fn publish(&self, kind: EventKind, summary: String, payload: serde_json::Value) {
        self.inner.bus.publish(Event::new(kind, summary, payload));
    }

    pub(crate) async fn require_task(&self, id: TaskId) -> Result<Task, TaskError> {
        self.tasks()
            .get(id)
            .await?
            .ok_or_else(|| TaskError::not_found("task", id))
    }

    pub(crate) async fn require_project(&self, id: ProjectId) -> Result<Project, TaskError> {
        self.projects()
            .get(id)
            .await?
            .ok_or_else(|| TaskError::not_found("project", id))
    }

    pub(crate) async fn require_company(&self, id: CompanyId) -> Result<(), TaskError> {
        if self.refs().company_exists(id).await? {
            Ok(())
        } else {
            Err(TaskError::not_found("company", id))
        }
    }

    /// Persist a task that is known to exist.
    pub(crate) async fn save_task(&self, task: &Task) -> Result<(), TaskError> {
        if self.tasks().update(task).await? {
            Ok(())
        } else {
            Err(TaskError::not_found("task", task.id))
        }
    }

    /// All tasks and dependency edges of a company, read consistently enough
    /// for graph work (callers that mutate hold the write lock).
    pub(crate) async fn snapshot(&self, company: CompanyId) -> Result<Snapshot, TaskError> {
        let tasks = self.tasks().list(&TaskFilter::company(company)).await?;
        let edges = self.deps().edges_for_company(company).await?;
        Ok(Snapshot { tasks, edges })
    }
}

/// Current time at the precision the database stores (microseconds), so a
/// value returned from a mutation equals the one read back later.
pub(crate) fn now() -> DateTime<Utc> {
    aai_core::now().trunc_subsecs(6)
}

/// Trimmed, non-empty text or an `Invalid` error naming the field.
pub(crate) fn required_text(field: &str, value: &str) -> Result<String, TaskError> {
    let v = value.trim();
    if v.is_empty() {
        Err(TaskError::invalid(format!("{field} must not be empty")))
    } else {
        Ok(v.to_string())
    }
}
