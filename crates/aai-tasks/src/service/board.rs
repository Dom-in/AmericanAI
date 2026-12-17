//! Board presentation: custom statuses, the column list, lanes and phases.

use super::tasks::{task_payload, with as merge};
use super::{TaskService, required_text};
use crate::board::{
    BoardColumn, ColumnKey, CustomStatus, builtin_columns, column_of, merge_columns,
    normalize_phase,
};
use crate::error::TaskError;
use crate::ids::CustomStatusId;
use crate::milestone::rank_order;
use crate::model::Task;
use crate::repo::TaskFilter;
use crate::status::TaskStatus;
use aai_core::EventKind;
use aai_core::id::{CompanyId, ProjectId, TaskId};
use serde::{Deserialize, Serialize};
use serde_json::json;

/// Input for [`TaskService::create_custom_status`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewCustomStatus {
    pub company: CompanyId,
    pub name: String,
    /// Free-form colour token for the UI. May be empty.
    #[serde(default)]
    pub colour: String,
    /// The core status tasks in this column really have.
    pub maps_to: TaskStatus,
    /// Position among the columns (built-ins sit at 100, 200, ... 1500).
    /// Defaults to just after the built-in column of `maps_to`.
    #[serde(default)]
    pub order: Option<i64>,
}

/// Fields to change on a custom status; `None` leaves a field untouched.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct CustomStatusPatch {
    pub name: Option<String>,
    pub colour: Option<String>,
    /// Remapping detaches the tasks currently in the column (they keep their
    /// real status and fall back to its built-in column).
    pub maps_to: Option<TaskStatus>,
    pub order: Option<i64>,
}

/// One column of a board with the tasks in it, in manual order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BoardLane {
    pub column: BoardColumn,
    pub tasks: Vec<Task>,
}

/// A company's (or one project's) Kanban board.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Board {
    pub company: CompanyId,
    pub project: Option<ProjectId>,
    /// Every column in display order, empty ones included.
    pub lanes: Vec<BoardLane>,
}

const MAX_COLOUR_LEN: usize = 32;

fn clean_colour(colour: &str) -> Result<String, TaskError> {
    let c = colour.trim();
    if c.chars().count() > MAX_COLOUR_LEN {
        return Err(TaskError::invalid(format!(
            "colour must be at most {MAX_COLOUR_LEN} characters"
        )));
    }
    Ok(c.to_string())
}

impl TaskService {
    /// Define a custom board column for a company. Its name must be unique
    /// among the company's custom columns and must not shadow a built-in one.
    pub async fn create_custom_status(
        &self,
        new: NewCustomStatus,
    ) -> Result<CustomStatus, TaskError> {
        let _guard = self.lock().await;
        self.require_company(new.company).await?;
        let name = self.check_custom_name(new.company, &new.name, None).await?;
        let default_order = builtin_columns()
            .iter()
            .find(|c| c.key == ColumnKey::Core(new.maps_to))
            .map_or(0, |c| c.order + 50);
        let status = CustomStatus {
            id: CustomStatusId::new(),
            company: new.company,
            name,
            colour: clean_colour(&new.colour)?,
            maps_to: new.maps_to,
            order: new.order.unwrap_or(default_order),
            created_at: self.now(),
        };
        self.board_repo().insert_status(&status).await?;
        self.publish(
            EventKind::SettingsChanged,
            format!(
                "Added board column \"{}\" ({})",
                status.name, status.maps_to
            ),
            json!({"change": "custom_status_created", "company_id": status.company,
                   "custom_status_id": status.id, "maps_to": status.maps_to}),
        );
        Ok(status)
    }

    /// Edit a custom board column.
    pub async fn update_custom_status(
        &self,
        id: CustomStatusId,
        patch: CustomStatusPatch,
    ) -> Result<CustomStatus, TaskError> {
        let _guard = self.lock().await;
        let mut status = self.require_custom_status(id).await?;
        if let Some(name) = patch.name {
            status.name = self
                .check_custom_name(status.company, &name, Some(id))
                .await?;
        }
        if let Some(colour) = patch.colour {
            status.colour = clean_colour(&colour)?;
        }
        if let Some(order) = patch.order {
            status.order = order;
        }
        let mut detached = 0;
        if let Some(maps_to) = patch.maps_to
            && maps_to != status.maps_to
        {
            // Tasks in the column have the old status; they cannot follow the remap.
            detached = self.tasks().clear_custom_status(id).await?;
            status.maps_to = maps_to;
        }
        if !self.board_repo().update_status(&status).await? {
            return Err(TaskError::not_found("custom status", id));
        }
        self.publish(
            EventKind::SettingsChanged,
            format!("Updated board column \"{}\"", status.name),
            json!({"change": "custom_status_updated", "company_id": status.company,
                   "custom_status_id": status.id, "maps_to": status.maps_to, "detached_tasks": detached}),
        );
        Ok(status)
    }

    /// Remove a custom board column. Its tasks keep their real status and
    /// fall back to that status's built-in column.
    pub async fn delete_custom_status(&self, id: CustomStatusId) -> Result<(), TaskError> {
        let _guard = self.lock().await;
        let status = self.require_custom_status(id).await?;
        let detached = self.tasks().clear_custom_status(id).await?;
        if !self.board_repo().delete_status(id).await? {
            return Err(TaskError::not_found("custom status", id));
        }
        self.publish(
            EventKind::SettingsChanged,
            format!("Removed board column \"{}\"", status.name),
            json!({"change": "custom_status_deleted", "company_id": status.company,
                   "custom_status_id": id, "detached_tasks": detached}),
        );
        Ok(())
    }

    /// A company's custom statuses in column order.
    pub async fn list_custom_statuses(
        &self,
        company: CompanyId,
    ) -> Result<Vec<CustomStatus>, TaskError> {
        Ok(self.board_repo().list_statuses(company).await?)
    }

    /// The ordered columns of a company's board: the built-in ones (the
    /// thirteen core statuses plus the Researching and Developing phases of
    /// In Progress) merged with the company's custom columns by `order`.
    pub async fn board_columns(&self, company: CompanyId) -> Result<Vec<BoardColumn>, TaskError> {
        self.require_company(company).await?;
        Ok(merge_columns(
            &self.board_repo().list_statuses(company).await?,
        ))
    }

    /// The board itself: every column with its tasks in manual order,
    /// for the whole company or one project.
    pub async fn board(
        &self,
        company: CompanyId,
        project: Option<ProjectId>,
    ) -> Result<Board, TaskError> {
        let columns = self.board_columns(company).await?;
        let mut filter = TaskFilter::company(company);
        filter.project = project;
        let mut tasks = self.tasks().list(&filter).await?;
        tasks.sort_by(rank_order);
        let mut lanes: Vec<BoardLane> = columns
            .into_iter()
            .map(|column| BoardLane {
                column,
                tasks: Vec::new(),
            })
            .collect();
        for task in tasks {
            let key = column_of(&task);
            let fallback = ColumnKey::Core(task.status);
            let index = lanes
                .iter()
                .position(|l| l.column.key == key)
                .or_else(|| lanes.iter().position(|l| l.column.key == fallback));
            if let Some(i) = index {
                lanes[i].tasks.push(task);
            }
        }
        Ok(Board {
            company,
            project,
            lanes,
        })
    }

    /// Set or clear the phase of work in progress ("researching",
    /// "developing" or any label). Presentation only: no rule looks at it.
    /// A phase can only be set while the task is InProgress and is cleared
    /// automatically when the task leaves InProgress.
    pub async fn set_phase(&self, task: TaskId, phase: Option<String>) -> Result<Task, TaskError> {
        let _guard = self.lock().await;
        let mut t = self.require_task(task).await?;
        let phase = phase.as_deref().and_then(normalize_phase);
        if phase.is_some() && t.status != TaskStatus::InProgress {
            return Err(TaskError::Conflict(format!(
                "task \"{}\" is {}; only work in progress has a phase",
                t.title, t.status
            )));
        }
        if phase == t.phase {
            return Ok(t);
        }
        t.phase = phase;
        t.updated_at = self.now();
        self.save_task(&t).await?;
        self.publish(
            EventKind::TaskUpdated,
            match &t.phase {
                Some(p) => format!("Task \"{}\" is now {p}", t.title),
                None => format!("Task \"{}\" phase cleared", t.title),
            },
            merge(
                task_payload(&t),
                json!({"change": "phase", "phase": t.phase}),
            ),
        );
        Ok(t)
    }

    async fn require_custom_status(&self, id: CustomStatusId) -> Result<CustomStatus, TaskError> {
        self.board_repo()
            .get_status(id)
            .await?
            .ok_or_else(|| TaskError::not_found("custom status", id))
    }

    async fn check_custom_name(
        &self,
        company: CompanyId,
        name: &str,
        except: Option<CustomStatusId>,
    ) -> Result<String, TaskError> {
        let name = required_text("column name", name)?;
        if builtin_columns()
            .iter()
            .any(|c| c.name.eq_ignore_ascii_case(&name))
        {
            return Err(TaskError::Conflict(format!(
                "\"{name}\" is a built-in column"
            )));
        }
        if self
            .board_repo()
            .status_name_taken(company, &name, except)
            .await?
        {
            return Err(TaskError::Conflict(format!(
                "this company already has a column named \"{name}\""
            )));
        }
        Ok(name)
    }
}
