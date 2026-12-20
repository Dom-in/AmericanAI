//! "Check my setup": model-free checks of an AmericanAI installation.
//!
//! [`run_checkup`] reads the database (read-only `SELECT`s and the public
//! types of the crates that own the data) and returns a [`Report`] of
//! [`Finding`]s. Each finding has a stable id (`AAI-SEC-001`, see [`ids`]),
//! a [`Severity`], a plain-language title and explanation, and optionally a
//! [`Fix`]: a description of a change the application may make **after the
//! owner clicks**. Nothing in this crate changes anything.
//!
//! Groups of checks run independently. A group that cannot read what it
//! needs reports one "could not check: reason" finding (`AAI-xxx-000`) and
//! the other groups still run; a failure is never shown as "all clear".
//!
//! | Group | Area |
//! |---|---|
//! | `AAI-SEC` | app lock, audit-trail markers, security policy |
//! | `AAI-BAK` | backups |
//! | `AAI-ORG` | company approval and hiring policies, employee authority |
//! | `AAI-MCP` | external tool servers |
//! | `AAI-SKL` | skill packages |
//! | `AAI-BRG` | paired Bridge devices |
//! | `AAI-HLT` | repeated failures, stalled runs, waiting approvals |
//! | `AAI-CST` | recorded costs: outliers, per-task limits, budgets |

mod checks;
pub mod error;
pub mod finding;
pub mod ids;
pub mod paths;
pub mod signature;
mod sql;
pub mod storage;

pub use error::{CheckError, CheckResult};
pub use finding::{
    CheckStatus, CheckSummary, Finding, FindingKind, Fix, FixAction, Report, Severity, Subject,
};

use aai_storage::Db;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Thresholds. The defaults are what the Settings page should use unless the
/// owner changes them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CheckupConfig {
    /// A newest completed backup older than this is reported.
    pub backup_max_age_days: u32,
    /// Window for grouping repeated failures.
    pub failure_window_hours: u32,
    /// Identical failures in the window before they are reported.
    pub repeat_threshold: u32,
    /// A working run with no recorded progress for this long is stalled.
    pub stall_after_minutes: u32,
    /// Pending approvals older than this are reported.
    pub approval_wait_hours: u32,
    /// Window for cost checks.
    pub cost_window_days: u32,
    /// A task costing at least this many times the median task ...
    pub outlier_multiple: f64,
    /// ... and at least this much is an outlier ...
    pub outlier_min_usd: f64,
    /// ... provided at least this many tasks have recorded costs.
    pub outlier_min_tasks: u32,
    /// Share of a monthly budget at which a warning is given.
    pub budget_warn_fraction: f64,
    /// A paired device with powers, unseen for this long, is reported.
    pub dormant_peer_days: u32,
}

impl Default for CheckupConfig {
    fn default() -> Self {
        Self {
            backup_max_age_days: 7,
            failure_window_hours: 24,
            repeat_threshold: 3,
            stall_after_minutes: 30,
            approval_wait_hours: 24,
            cost_window_days: 30,
            outlier_multiple: 5.0,
            outlier_min_usd: 1.0,
            outlier_min_tasks: 5,
            budget_warn_fraction: 0.8,
            dormant_peer_days: 30,
        }
    }
}

/// Facts about the machine the checks cannot read from the database.
#[derive(Debug, Clone, PartialEq)]
pub struct CheckContext {
    pub now: DateTime<Utc>,
    /// The owner's home folder (e.g. `%USERPROFILE%`), so folder grants that
    /// cover it are recognised even outside `C:\Users`. `None` if unknown.
    pub home_dir: Option<PathBuf>,
}

impl CheckContext {
    /// The current time and the home folder from the environment.
    pub fn from_environment() -> Self {
        let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"));
        Self {
            now: aai_core::now(),
            home_dir: home.map(PathBuf::from),
        }
    }
}

/// Run every check group and collect the findings, most severe first.
pub async fn run_checkup(db: &Db, config: &CheckupConfig, context: &CheckContext) -> Report {
    let cx = checks::Ctx {
        pool: db.pool(),
        config,
        now: context.now,
        home: context.home_dir.as_deref(),
    };
    let mut findings = Vec::new();
    let mut summaries = Vec::new();
    let mut record = |group: &str, area: &str, cnc: &str, result: CheckResult<Vec<Finding>>| {
        let status = match result {
            Ok(found) => {
                let n = found.len();
                findings.extend(found);
                CheckStatus::Ran { findings: n }
            }
            Err(e) => {
                let reason = e.to_string();
                findings.push(Finding::could_not_check(cnc, area, &reason));
                CheckStatus::CouldNotCheck { reason }
            }
        };
        summaries.push(CheckSummary {
            group: group.to_string(),
            area: area.to_string(),
            status,
        });
    };

    record(
        "AAI-SEC",
        "security settings",
        ids::SEC_COULD_NOT_CHECK,
        checks::security::run(&cx).await,
    );
    record(
        "AAI-BAK",
        "backups",
        ids::BAK_COULD_NOT_CHECK,
        checks::backup::run(&cx).await,
    );
    record(
        "AAI-ORG",
        "companies and employees",
        ids::ORG_COULD_NOT_CHECK,
        checks::org::run(&cx).await,
    );
    record(
        "AAI-MCP",
        "MCP servers",
        ids::MCP_COULD_NOT_CHECK,
        checks::mcp::run(&cx).await,
    );
    record(
        "AAI-SKL",
        "skills",
        ids::SKL_COULD_NOT_CHECK,
        checks::skills::run(&cx).await,
    );
    record(
        "AAI-BRG",
        "Bridge devices",
        ids::BRG_COULD_NOT_CHECK,
        checks::bridge::run(&cx).await,
    );
    record(
        "AAI-HLT",
        "workforce health",
        ids::HLT_COULD_NOT_CHECK,
        checks::health::run(&cx).await,
    );
    record(
        "AAI-CST",
        "costs",
        ids::CST_COULD_NOT_CHECK,
        checks::costs::run(&cx).await,
    );

    findings.sort_by(|a, b| b.severity.cmp(&a.severity).then_with(|| a.id.cmp(&b.id)));
    Report {
        generated_at: context.now,
        findings,
        checks: summaries,
    }
}
