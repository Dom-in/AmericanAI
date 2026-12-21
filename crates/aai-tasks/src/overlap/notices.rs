//! Overlap notices: what the board shows about overlapping work, kept in the
//! database (migration 0076) so they survive a restart.
//!
//! A notice says that a task was held or warned at start because it shares
//! files with work under way, or that one of its file writes (or commits)
//! was held, warned or refused because another task holds the file. The
//! notices of a task go when it ends; so do the notices about it, and the
//! tasks that were held behind it are named so the application can start
//! them. Coordination only, like the leases.

use crate::repo::NoticeRepo;
use aai_core::id::{CompanyId, TaskId};
use aai_storage::{Db, StorageError};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;

/// What kind of overlap a notice reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OverlapKind {
    /// The task waits until the other one ends (company setting).
    Held,
    /// It was held when everything was stopped: the owner starts it now.
    /// Worked out when asked, never stored.
    OwnerStart,
    /// The task runs next to the other one; the overlap is a warning.
    Warned,
    /// Both are under way and their leases meet. Worked out when asked,
    /// never stored.
    RunningTogether,
    /// A file write (or commit) was not run: another task holds the file.
    WriteHeld,
    /// A file write (or commit or push) ran although another task holds the file.
    WriteWarned,
    /// A delete or move of another task's files was refused (always).
    DeleteRefused,
}

impl OverlapKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Held => "held",
            Self::OwnerStart => "owner_start",
            Self::Warned => "warned",
            Self::RunningTogether => "running_together",
            Self::WriteHeld => "write_held",
            Self::WriteWarned => "write_warned",
            Self::DeleteRefused => "delete_refused",
        }
    }

    /// Decided when the task starts (replaced at its next start).
    pub fn is_start(self) -> bool {
        matches!(self, Self::Held | Self::Warned)
    }
}

impl fmt::Display for OverlapKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for OverlapKind {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        Ok(match s {
            "held" => Self::Held,
            "owner_start" => Self::OwnerStart,
            "warned" => Self::Warned,
            "running_together" => Self::RunningTogether,
            "write_held" => Self::WriteHeld,
            "write_warned" => Self::WriteWarned,
            "delete_refused" => Self::DeleteRefused,
            other => return Err(format!("unknown OverlapKind {other:?}")),
        })
    }
}

/// One overlap as the board shows it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OverlapNotice {
    pub company_id: CompanyId,
    pub task_id: TaskId,
    pub other_task_id: TaskId,
    pub other_title: String,
    pub kind: OverlapKind,
    pub files: Vec<String>,
    pub modules: Vec<String>,
    /// For people: what is shared and what was done about it.
    pub reason: String,
    pub at: DateTime<Utc>,
}

/// The notice store.
#[derive(Clone)]
pub struct OverlapNotices {
    repo: NoticeRepo,
}

impl OverlapNotices {
    pub fn new(db: &Db) -> Self {
        Self {
            repo: NoticeRepo::new(db.pool().clone()),
        }
    }

    /// Replace the start-time notices of a task (held or warned); the
    /// notices about its writes are kept.
    pub async fn set_start(
        &self,
        task: TaskId,
        notices: &[OverlapNotice],
    ) -> Result<(), StorageError> {
        let mut tx = self.repo.begin().await?;
        NoticeRepo::delete_start(&mut tx, task).await?;
        for n in notices.iter().filter(|n| n.kind.is_start()) {
            NoticeRepo::upsert(&mut tx, n).await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Add a notice, replacing one of the same kind about the same other task.
    /// `RunningTogether` and `OwnerStart` are never stored (it is worked out from the leases).
    pub async fn add(&self, notice: &OverlapNotice) -> Result<(), StorageError> {
        if matches!(
            notice.kind,
            OverlapKind::RunningTogether | OverlapKind::OwnerStart
        ) {
            return Ok(());
        }
        let mut tx = self.repo.begin().await?;
        NoticeRepo::upsert(&mut tx, notice).await?;
        tx.commit().await?;
        Ok(())
    }

    /// The task ended: drop its notices and those about it. Returns the
    /// tasks that were held behind it, by id. Their `held` notices stay until
    /// they start ([`Self::set_start`]), so a wait is never forgotten.
    pub async fn ended(&self, task: TaskId) -> Result<Vec<TaskId>, StorageError> {
        let mut tx = self.repo.begin().await?;
        let mut waiting = NoticeRepo::held_behind(&mut tx, task).await?;
        NoticeRepo::delete_involving(&mut tx, task).await?;
        tx.commit().await?;
        waiting.sort();
        waiting.dedup();
        Ok(waiting)
    }

    /// Every `held` notice, of all companies, by task.
    pub async fn held(&self) -> Result<Vec<OverlapNotice>, StorageError> {
        self.repo.held().await
    }

    /// The stored notices of a company's tasks.
    pub async fn for_company(
        &self,
        company: CompanyId,
    ) -> Result<Vec<OverlapNotice>, StorageError> {
        self.repo.for_company(company).await
    }
}
