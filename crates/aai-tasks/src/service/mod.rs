//! [`TaskService`]: the validated, event-publishing API over projects and tasks.
//!
//! Split by responsibility:
//! * `projects` – project CRUD and status.
//! * `tasks` – task creation, edits, queries, assignment and dependency edits.
//! * `transitions` – status changes, their gates and their knock-on effects.
//! * `pause` – human holds over a task, project, department or company.
//! * `moves` – Kanban moves (with structured refusals) and manual ordering.
//! * `board` – custom statuses, board columns, phases.
//! * `milestones` – milestones, their derived state and the roadmap.
//! * `merge` – "done" waits for the merge of the task's pull requests.
//! * `claims` – atomic claims, links, completion reports, progress notes.
//! * `overrides` – authorised dependency overrides.
//! * `history` – status history, time accounting and the task timeline.
//! * `search` – full-text search, sorted listings and saved views.
//! * `reports` – department, project and period reporting.

mod board;
mod claims;
mod delegation;
mod history;
mod merge;
mod milestones;
mod moves;
mod overrides;
mod pause;
mod projects;
mod reports;
mod results;
mod search;
mod snapshot;
mod tasks;
mod transitions;

pub use board::{Board, BoardLane, CustomStatusPatch, NewCustomStatus};
pub use claims::Claim;
pub use delegation::DEFAULT_MAX_REDELEGATIONS;
pub use history::{TimelineEntry, TimelineSource};
pub use milestones::{MilestonePatch, NewMilestone};
pub use moves::{MoveOutcome, MoveRefusal, MoveRefusalKind, Placement};
pub use pause::{PauseOutcome, PausedTask, ResumeOutcome, ResumedTask};
pub use projects::{NewProject, ProjectPatch};
pub use reports::{DayCount, DepartmentProgress, ProjectDashboard, ReportRange, TaskReports};
pub use search::{NewSavedView, SavedViewPatch, SearchBackend};
pub use tasks::{NewTask, TaskDetail, TaskNode, TaskPatch};
pub use transitions::{StatusChange, Transition, TransitionOutcome};

pub(crate) use snapshot::Snapshot;

use crate::actor::{Actor, AuthorityView, Origin};
use crate::error::TaskError;
use crate::model::{Project, Task};
use crate::repo::{
    BoardRepo, DelegationRepo, DependencyRepo, HistoryRepo, LinkRepo, MergeRepo, MilestoneRepo,
    ProjectRepo, RefRepo, SearchRepo, TaskFilter, TaskRepo,
};
use aai_core::id::{CompanyId, EmployeeId, ProjectId, TaskId};
use aai_core::{Event, EventBus, EventKind};
use aai_storage::Db;
use chrono::{DateTime, SubsecRound, Utc};
use std::sync::Arc;
use tokio::sync::{Mutex, OnceCell};

/// A source of the current time. Injected so time accounting can be tested
/// (and audited) without sleeping.
pub type Clock = Arc<dyn Fn() -> DateTime<Utc> + Send + Sync>;

/// The project and task engine. Cheap to clone; all clones share state.
///
/// A handle carries the [`Actor`] its mutations are attributed to
/// ([`TaskService::acting_as`]); a freshly built service acts as
/// [`Actor::System`].
#[derive(Clone)]
pub struct TaskService {
    inner: Arc<Inner>,
    actor: Actor,
    /// What set this handle's actions in motion, recorded beside the actor.
    origin: Option<Origin>,
    authority: Option<Arc<dyn AuthorityView>>,
}

struct Inner {
    bus: EventBus,
    clock: Clock,
    projects: ProjectRepo,
    tasks: TaskRepo,
    deps: DependencyRepo,
    refs: RefRepo,
    history: HistoryRepo,
    milestones: MilestoneRepo,
    board: BoardRepo,
    links: LinkRepo,
    merges: MergeRepo,
    search: SearchRepo,
    delegations: DelegationRepo,
    /// Whether the FTS5 index is usable, decided on first search.
    fts_available: OnceCell<bool>,
    /// Serialises mutations. Every rule here is "read, validate, write, then
    /// adjust related tasks"; interleaving two of those could e.g. start a task
    /// whose dependency is being failed at the same moment.
    write_lock: Mutex<()>,
}

impl TaskService {
    pub fn new(db: Db, bus: EventBus) -> Self {
        Self::with_clock(db, bus, Arc::new(aai_core::now))
    }

    /// Like [`TaskService::new`] with an injected clock. Every timestamp the
    /// service writes and every "now" it compares against comes from `clock`.
    pub fn with_clock(db: Db, bus: EventBus, clock: Clock) -> Self {
        let pool = db.pool().clone();
        Self {
            inner: Arc::new(Inner {
                bus,
                clock,
                projects: ProjectRepo::new(pool.clone()),
                tasks: TaskRepo::new(pool.clone()),
                deps: DependencyRepo::new(pool.clone()),
                refs: RefRepo::new(pool.clone()),
                history: HistoryRepo::new(pool.clone()),
                milestones: MilestoneRepo::new(pool.clone()),
                board: BoardRepo::new(pool.clone()),
                links: LinkRepo::new(pool.clone()),
                merges: MergeRepo::new(pool.clone()),
                delegations: DelegationRepo::new(pool.clone()),
                search: SearchRepo::new(pool),
                fts_available: OnceCell::new(),
                write_lock: Mutex::new(()),
            }),
            actor: Actor::System,
            origin: None,
            authority: None,
        }
    }

    /// A handle onto the same engine whose mutations are attributed to
    /// `actor`: recorded in the status history and in every event payload
    /// (`"actor"`). `svc.acting_as(Actor::Owner).transition(..)`.
    ///
    /// The new handle has no [`Origin`]: an origin belongs to the actor it
    /// was given with ([`Self::acting_with_origin`]).
    pub fn acting_as(&self, actor: Actor) -> Self {
        Self {
            inner: self.inner.clone(),
            actor,
            origin: None,
            authority: self.authority.clone(),
        }
    }

    /// Like [`Self::acting_as`], also naming what set the actions in motion:
    /// `svc.acting_with_origin(Actor::System, Origin::automation(id))`. The
    /// origin is recorded in the status history beside the actor and in
    /// every event payload (`"origin"`), so the history reads "the system,
    /// for automation X" and loop guards can recognise their own work.
    pub fn acting_with_origin(&self, actor: Actor, origin: Origin) -> Self {
        Self {
            inner: self.inner.clone(),
            actor,
            origin: Some(origin),
            authority: self.authority.clone(),
        }
    }

    /// A handle that consults `authority` for decisions needing organisational
    /// authority (dependency overrides). Without one, only the owner has it.
    pub fn with_authority(&self, authority: Arc<dyn AuthorityView>) -> Self {
        Self {
            inner: self.inner.clone(),
            actor: self.actor,
            origin: self.origin.clone(),
            authority: Some(authority),
        }
    }

    /// Who this handle acts as.
    pub fn actor(&self) -> Actor {
        self.actor
    }

    /// What set this handle's actions in motion, if it was given one.
    pub fn origin(&self) -> Option<&Origin> {
        self.origin.as_ref()
    }

    pub(crate) fn authority(&self) -> Option<&Arc<dyn AuthorityView>> {
        self.authority.as_ref()
    }

    pub(crate) fn projects(&self) -> &ProjectRepo {
        &self.inner.projects
    }

    pub(crate) fn tasks(&self) -> &TaskRepo {
        &self.inner.tasks
    }

    pub(crate) fn delegations(&self) -> &DelegationRepo {
        &self.inner.delegations
    }

    pub(crate) fn deps(&self) -> &DependencyRepo {
        &self.inner.deps
    }

    pub(crate) fn refs(&self) -> &RefRepo {
        &self.inner.refs
    }

    pub(crate) fn history(&self) -> &HistoryRepo {
        &self.inner.history
    }

    pub(crate) fn milestones(&self) -> &MilestoneRepo {
        &self.inner.milestones
    }

    pub(crate) fn board_repo(&self) -> &BoardRepo {
        &self.inner.board
    }

    pub(crate) fn links(&self) -> &LinkRepo {
        &self.inner.links
    }

    pub(crate) fn merges(&self) -> &MergeRepo {
        &self.inner.merges
    }

    pub(crate) fn search_repo(&self) -> &SearchRepo {
        &self.inner.search
    }

    pub(crate) fn fts_cell(&self) -> &OnceCell<bool> {
        &self.inner.fts_available
    }

    pub(crate) async fn lock(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.inner.write_lock.lock().await
    }

    /// Current time from the service's clock, at the precision the database
    /// stores (microseconds), so a value returned from a mutation equals the
    /// one read back later.
    pub(crate) fn now(&self) -> DateTime<Utc> {
        (self.inner.clock)().trunc_subsecs(6)
    }

    /// How to name an employee in a summary: their display name, or
    /// `employee <id>` when the name is unknown or cannot be read (a summary
    /// is never refused over this).
    pub(crate) async fn employee_label(&self, id: EmployeeId) -> String {
        match self.refs().employee_name(id).await {
            Ok(Some(name)) => name,
            Ok(None) => format!("employee {id}"),
            Err(e) => {
                tracing::warn!(employee = %id, error = %e, "could not read an employee name for a summary");
                format!("employee {id}")
            }
        }
    }

    /// Publish an event, stamping it with this handle's actor and, when it
    /// has one, its origin (`"origin": "automation:<id>"`; no key otherwise).
    pub(crate) fn publish(&self, kind: EventKind, summary: String, mut payload: serde_json::Value) {
        if let Some(object) = payload.as_object_mut() {
            object.insert("actor".to_string(), serde_json::json!(self.actor));
            if let Some(origin) = &self.origin {
                object.insert("origin".to_string(), serde_json::json!(origin));
            }
        }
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

/// Trimmed, non-empty text or an `Invalid` error naming the field.
pub(crate) fn required_text(field: &str, value: &str) -> Result<String, TaskError> {
    let v = value.trim();
    if v.is_empty() {
        Err(TaskError::invalid(format!("{field} must not be empty")))
    } else {
        Ok(v.to_string())
    }
}

/// Trimmed text, or `None` when it is empty.
pub(crate) fn optional_text(value: Option<String>) -> Option<String> {
    value
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}
