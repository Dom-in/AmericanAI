//! Expiring leases on files and modules while runs are going.
//!
//! When a task starts, its predicted footprint is leased; when its run
//! writes a file, that file is leased as `written`. Another task about to
//! write a leased file is told who holds it (and held, depending on the
//! company setting) instead of silently overwriting it.
//!
//! Nothing can deadlock on a lease: every lease has an expiry. A run that is
//! working renews its leases ([`WorkLeases::renew`]); a run that ends or is
//! cancelled releases them ([`WorkLeases::release_task`]); a run whose
//! process crashed stops renewing, and its leases lapse after the TTL. At
//! startup [`WorkLeases::release_all_except`] clears what a crash left behind
//! straight away. Expired leases are never reported.

use super::predict::Footprint;
use crate::repo::LeaseRepo;
use aai_core::id::{CompanyId, RunId, TaskId};
use aai_storage::{Db, StorageError};
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::str::FromStr;

/// How long a lease lives without being renewed.
pub const DEFAULT_LEASE_TTL_SECS: i64 = 15 * 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LeaseScope {
    File,
    Module,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LeaseKind {
    /// From the task's predicted footprint; nothing written yet.
    Predicted,
    /// The run has written this file.
    Written,
}

macro_rules! str_enum {
    ($t:ty { $($v:ident => $s:literal),+ }) => {
        impl $t {
            pub fn as_str(self) -> &'static str {
                match self { $(Self::$v => $s),+ }
            }
        }
        impl fmt::Display for $t {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(self.as_str())
            }
        }
        impl FromStr for $t {
            type Err = String;
            fn from_str(s: &str) -> Result<Self, String> {
                match s {
                    $($s => Ok(Self::$v),)+
                    other => Err(format!("unknown {} {other:?}", stringify!($t))),
                }
            }
        }
    };
}
str_enum!(LeaseScope { File => "file", Module => "module" });
str_enum!(LeaseKind { Predicted => "predicted", Written => "written" });

/// One lease.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Lease {
    pub company: CompanyId,
    pub task: TaskId,
    pub run: Option<RunId>,
    pub scope: LeaseScope,
    /// Repository-relative, `/`-separated.
    pub path: String,
    pub kind: LeaseKind,
    pub acquired_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
}

/// The lease store with its time-to-live. Every method takes `now`, so
/// expiry is decided by the caller's clock (and is testable).
#[derive(Clone)]
pub struct WorkLeases {
    repo: LeaseRepo,
    ttl: Duration,
}

impl WorkLeases {
    pub fn new(db: &Db) -> Self {
        Self::with_ttl(db, Duration::seconds(DEFAULT_LEASE_TTL_SECS))
    }

    /// A TTL below one second is raised to one second.
    pub fn with_ttl(db: &Db, ttl: Duration) -> Self {
        Self {
            repo: LeaseRepo::new(db.pool().clone()),
            ttl: ttl.max(Duration::seconds(1)),
        }
    }

    pub fn ttl(&self) -> Duration {
        self.ttl
    }

    /// Lease a task's predicted footprint for its run.
    pub async fn lease_footprint(
        &self,
        company: CompanyId,
        task: TaskId,
        run: Option<RunId>,
        footprint: &Footprint,
        now: DateTime<Utc>,
    ) -> Result<(), StorageError> {
        let until = now + self.ttl;
        for f in &footprint.files {
            self.repo
                .upsert(
                    company,
                    task,
                    run,
                    LeaseScope::File,
                    f,
                    LeaseKind::Predicted,
                    now,
                    until,
                )
                .await?;
        }
        for m in &footprint.modules {
            self.repo
                .upsert(
                    company,
                    task,
                    run,
                    LeaseScope::Module,
                    m,
                    LeaseKind::Predicted,
                    now,
                    until,
                )
                .await?;
        }
        Ok(())
    }

    /// Record that a task's run wrote these files.
    pub async fn lease_written(
        &self,
        company: CompanyId,
        task: TaskId,
        run: Option<RunId>,
        files: &[String],
        now: DateTime<Utc>,
    ) -> Result<(), StorageError> {
        let until = now + self.ttl;
        for f in files {
            self.repo
                .upsert(
                    company,
                    task,
                    run,
                    LeaseScope::File,
                    f,
                    LeaseKind::Written,
                    now,
                    until,
                )
                .await?;
        }
        Ok(())
    }

    /// Keep a working task's leases alive for another TTL.
    pub async fn renew(&self, task: TaskId, now: DateTime<Utc>) -> Result<u64, StorageError> {
        self.repo.renew(task, now + self.ttl).await
    }

    /// The task's run ended or was cancelled.
    pub async fn release_task(&self, task: TaskId) -> Result<u64, StorageError> {
        self.repo.delete_task(task).await
    }

    /// Clear the leases of every task not in `working`: for startup, when
    /// only the runs already started again can be working.
    pub async fn release_all_except(&self, working: &HashSet<TaskId>) -> Result<u64, StorageError> {
        let mut released = 0;
        for task in self.repo.task_ids().await? {
            if !working.contains(&task) {
                released += self.repo.delete_task(task).await?;
            }
        }
        Ok(released)
    }

    /// Live leases of a company (expired ones are removed first).
    pub async fn live(
        &self,
        company: CompanyId,
        now: DateTime<Utc>,
    ) -> Result<Vec<Lease>, StorageError> {
        self.repo.delete_expired(now).await?;
        self.repo.live(company, now).await
    }

    /// Live file leases on any of `files` held by tasks other than `task`.
    pub async fn holders(
        &self,
        company: CompanyId,
        task: TaskId,
        files: &[String],
        now: DateTime<Utc>,
    ) -> Result<Vec<Lease>, StorageError> {
        Ok(self
            .live(company, now)
            .await?
            .into_iter()
            .filter(|l| l.task != task && l.scope == LeaseScope::File && files.contains(&l.path))
            .collect())
    }

    /// The live leases of each task of the company as a footprint: the work
    /// under way, for [`super::admit`]. Ordered by task id.
    pub async fn footprints(
        &self,
        company: CompanyId,
        now: DateTime<Utc>,
    ) -> Result<Vec<(TaskId, Footprint)>, StorageError> {
        Ok(group(self.live(company, now).await?))
    }
}

/// Leases grouped into one footprint per task.
pub fn group(leases: Vec<Lease>) -> Vec<(TaskId, Footprint)> {
    let mut by_task: BTreeMap<TaskId, Footprint> = BTreeMap::new();
    for l in leases {
        let f = by_task.entry(l.task).or_default();
        match l.scope {
            LeaseScope::File => {
                f.files.insert(l.path);
            }
            LeaseScope::Module => {
                f.modules.insert(l.path);
            }
        }
    }
    by_task.into_iter().collect()
}
