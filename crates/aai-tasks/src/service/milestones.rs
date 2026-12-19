//! Milestones and the roadmap.

use super::{TaskService, optional_text, required_text};
use crate::error::TaskError;
use crate::ids::MilestoneId;
use crate::milestone::{
    Milestone, MilestoneProgress, MilestoneRecord, MilestoneStatus, Roadmap, build_roadmap,
    compute_milestone_progress, milestone_status,
};
use crate::model::Task;
use crate::repo::TaskFilter;
use aai_core::EventKind;
use aai_core::id::{CompanyId, ProjectId};
use chrono::{DateTime, SubsecRound, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;

/// Input for [`TaskService::create_milestone`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewMilestone {
    pub company: CompanyId,
    /// Restricts the milestone to one project's tasks when set.
    #[serde(default)]
    pub project: Option<ProjectId>,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub due_date: Option<DateTime<Utc>>,
    /// Development-phase label, e.g. "Phase 3".
    #[serde(default)]
    pub phase: Option<String>,
    /// Position on the roadmap. Defaults to after the company's last milestone.
    #[serde(default)]
    pub order: Option<i64>,
}

impl NewMilestone {
    pub fn new(company: CompanyId, name: impl Into<String>) -> Self {
        Self {
            company,
            project: None,
            name: name.into(),
            description: String::new(),
            due_date: None,
            phase: None,
            order: None,
        }
    }
}

/// Fields to change on a milestone; `None` leaves a field untouched. For the
/// clearable fields, `Some(None)` clears and `Some(Some(x))` sets.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct MilestonePatch {
    pub name: Option<String>,
    pub description: Option<String>,
    pub due_date: Option<Option<DateTime<Utc>>>,
    pub phase: Option<Option<String>>,
    pub order: Option<i64>,
}

fn milestone_payload(m: &MilestoneRecord) -> serde_json::Value {
    json!({"milestone_id": m.id, "company_id": m.company, "project_id": m.project, "name": m.name})
}

impl TaskService {
    /// Add a milestone to a company's roadmap.
    pub async fn create_milestone(&self, new: NewMilestone) -> Result<Milestone, TaskError> {
        let _guard = self.lock().await;
        self.require_company(new.company).await?;
        if let Some(pid) = new.project {
            let p = self.require_project(pid).await?;
            if p.company != new.company {
                return Err(TaskError::CrossCompany(format!(
                    "project {pid} belongs to another company"
                )));
            }
        }
        let at = self.now();
        let order = match new.order {
            Some(o) => o,
            None => self
                .milestones()
                .max_order(new.company)
                .await?
                .saturating_add(100),
        };
        let record = MilestoneRecord {
            id: MilestoneId::new(),
            company: new.company,
            project: new.project,
            name: required_text("milestone name", &new.name)?,
            description: new.description.trim().to_string(),
            due_date: new.due_date.map(|d| d.trunc_subsecs(6)),
            phase: optional_text(new.phase),
            order,
            reached_at: None,
            first_reached_at: None,
            reach_count: 0,
            created_at: at,
            updated_at: at,
        };
        self.milestones().insert(&record).await?;
        self.publish(
            EventKind::MilestoneCreated,
            format!("Created milestone \"{}\"", record.name),
            crate::service::tasks::with(
                milestone_payload(&record),
                json!({"phase": record.phase, "due_date": record.due_date}),
            ),
        );
        Ok(Milestone::from_record(record, std::iter::empty::<&Task>()))
    }

    /// Edit a milestone's name, description, due date, phase or position.
    /// Whether it is reached is not editable: that follows from its tasks.
    pub async fn update_milestone(
        &self,
        id: MilestoneId,
        patch: MilestonePatch,
    ) -> Result<Milestone, TaskError> {
        let _guard = self.lock().await;
        let mut record = self.require_milestone(id).await?;
        let mut changed = Vec::new();
        if let Some(name) = patch.name {
            record.name = required_text("milestone name", &name)?;
            changed.push("name");
        }
        if let Some(description) = patch.description {
            record.description = description.trim().to_string();
            changed.push("description");
        }
        if let Some(due) = patch.due_date {
            record.due_date = due.map(|d| d.trunc_subsecs(6));
            changed.push("due_date");
        }
        if let Some(phase) = patch.phase {
            record.phase = optional_text(phase);
            changed.push("phase");
        }
        if let Some(order) = patch.order {
            record.order = order;
            changed.push("order");
        }
        if !changed.is_empty() {
            record.updated_at = self.now();
            self.save_milestone(&record).await?;
            self.publish(
                EventKind::ProjectUpdated,
                format!(
                    "Updated milestone \"{}\" ({})",
                    record.name,
                    changed.join(", ")
                ),
                crate::service::tasks::with(
                    milestone_payload(&record),
                    json!({"change": "milestone_updated", "fields": changed}),
                ),
            );
        }
        let tasks = self.milestone_tasks(id).await?;
        Ok(Milestone::from_record(record, &tasks))
    }

    /// Remove a milestone. Its tasks are kept and merely detached.
    pub async fn delete_milestone(&self, id: MilestoneId) -> Result<(), TaskError> {
        let _guard = self.lock().await;
        let record = self.require_milestone(id).await?;
        let detached = self.milestone_tasks(id).await?.len();
        if !self.milestones().delete(id).await? {
            return Err(TaskError::not_found("milestone", id));
        }
        self.publish(
            EventKind::ProjectUpdated,
            format!("Deleted milestone \"{}\"", record.name),
            crate::service::tasks::with(
                milestone_payload(&record),
                json!({"change": "milestone_deleted", "detached_tasks": detached}),
            ),
        );
        Ok(())
    }

    pub async fn get_milestone(&self, id: MilestoneId) -> Result<Milestone, TaskError> {
        let record = self.require_milestone(id).await?;
        let tasks = self.milestone_tasks(id).await?;
        Ok(Milestone::from_record(record, &tasks))
    }

    /// A company's milestones in roadmap order (optionally one project's),
    /// each with its status derived from its tasks.
    pub async fn list_milestones(
        &self,
        company: CompanyId,
        project: Option<ProjectId>,
    ) -> Result<Vec<Milestone>, TaskError> {
        let records = self.milestones().list(company, project).await?;
        // Only tasks attached to some milestone can count for one.
        let tasks = self.tasks().with_any_milestone(company).await?;
        Ok(records
            .into_iter()
            .map(|r| {
                let id = r.id;
                Milestone::from_record(r, tasks.iter().filter(|t| t.milestone == Some(id)))
            })
            .collect())
    }

    /// Progress of a milestone, computed from its tasks right now with the
    /// same rules as project progress: cancelled tasks do not count, and
    /// `completion` is `None` when there is nothing to measure.
    pub async fn milestone_progress(
        &self,
        id: MilestoneId,
    ) -> Result<MilestoneProgress, TaskError> {
        let record = self.require_milestone(id).await?;
        let tasks = self.milestone_tasks(id).await?;
        let refs: Vec<&Task> = tasks.iter().collect();
        Ok(compute_milestone_progress(record, &refs, self.now()))
    }

    /// The roadmap: phases -> milestones -> tasks, with counts and completion
    /// at every level, plus the tasks no milestone claims.
    ///
    /// With `project` set, only that project's milestones and tasks are
    /// shown; a project task attached to a company-wide milestone then
    /// appears under `unscheduled`.
    pub async fn roadmap(
        &self,
        company: CompanyId,
        project: Option<ProjectId>,
    ) -> Result<Roadmap, TaskError> {
        self.require_company(company).await?;
        if let Some(pid) = project {
            let p = self.require_project(pid).await?;
            if p.company != company {
                return Err(TaskError::CrossCompany(format!(
                    "project {pid} belongs to another company"
                )));
            }
        }
        let milestones = self.milestones().list(company, project).await?;
        let mut filter = TaskFilter::company(company);
        filter.project = project;
        let tasks = self.tasks().list(&filter).await?;
        Ok(build_roadmap(
            company,
            project,
            milestones,
            &tasks,
            self.now(),
        ))
    }

    /// Bring a milestone's `reached_at` in line with its tasks. Called after
    /// anything that can change the answer: a task of the milestone changing
    /// status, or a task being attached or detached.
    ///
    /// * Every non-cancelled task Completed (and at least one exists), not yet
    ///   marked => mark it reached now and publish `MilestoneReached`. This
    ///   happens once per reach: later calls find it marked and do nothing.
    /// * Marked reached but open work has since been attached => the mark is
    ///   cleared (the milestone is re-opened, announced as a `ProjectUpdated`
    ///   event with `change = "milestone_reopened"`). `first_reached_at` and
    ///   `reach_count` keep the record; completing the new work reaches it again.
    pub(crate) async fn sync_milestone(&self, id: MilestoneId) -> Result<(), TaskError> {
        let Some(mut record) = self.milestones().get(id).await? else {
            return Ok(());
        };
        let tasks = self.milestone_tasks(id).await?;
        let reached = milestone_status(&tasks) == MilestoneStatus::Reached;
        match (reached, record.reached_at) {
            (true, None) => {
                let at = self.now();
                record.reached_at = Some(at);
                record.first_reached_at.get_or_insert(at);
                record.reach_count = record.reach_count.saturating_add(1);
                record.updated_at = at;
                self.save_milestone(&record).await?;
                self.publish(
                    EventKind::MilestoneReached,
                    format!("Milestone \"{}\" reached", record.name),
                    crate::service::tasks::with(
                        milestone_payload(&record),
                        json!({"reached_at": at, "reach_count": record.reach_count,
                               "completed_tasks": tasks.iter().filter(|t| t.status == crate::status::TaskStatus::Completed).count()}),
                    ),
                );
            }
            (false, Some(_)) => {
                record.reached_at = None;
                record.updated_at = self.now();
                self.save_milestone(&record).await?;
                self.publish(
                    EventKind::ProjectUpdated,
                    format!(
                        "Milestone \"{}\" re-opened: open work was added",
                        record.name
                    ),
                    crate::service::tasks::with(
                        milestone_payload(&record),
                        json!({"change": "milestone_reopened"}),
                    ),
                );
            }
            _ => {}
        }
        Ok(())
    }

    /// A task may join a milestone of its own company and, when the
    /// milestone belongs to a project, only from that project.
    pub(crate) async fn check_milestone_fits(
        &self,
        milestone: MilestoneId,
        company: CompanyId,
        project: Option<ProjectId>,
    ) -> Result<(), TaskError> {
        let m = self.require_milestone(milestone).await?;
        if m.company != company {
            return Err(TaskError::CrossCompany(format!(
                "milestone {milestone} belongs to another company"
            )));
        }
        if m.project.is_some() && m.project != project {
            return Err(TaskError::invalid(format!(
                "milestone \"{}\" belongs to a project; only tasks of that project can be attached to it",
                m.name
            )));
        }
        Ok(())
    }

    async fn require_milestone(&self, id: MilestoneId) -> Result<MilestoneRecord, TaskError> {
        self.milestones()
            .get(id)
            .await?
            .ok_or_else(|| TaskError::not_found("milestone", id))
    }

    async fn save_milestone(&self, record: &MilestoneRecord) -> Result<(), TaskError> {
        if self.milestones().update(record).await? {
            Ok(())
        } else {
            Err(TaskError::not_found("milestone", record.id))
        }
    }

    async fn milestone_tasks(&self, id: MilestoneId) -> Result<Vec<Task>, TaskError> {
        Ok(self
            .tasks()
            .list(&TaskFilter::default().with_milestone(id))
            .await?)
    }
}
