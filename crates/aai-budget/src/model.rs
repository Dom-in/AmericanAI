//! The budget subsystem's types.

use crate::error::{BudgetError, BudgetResult};
use crate::money::{Limit, Metric, format_micros, format_units};
use crate::period::{Period, Span};
use aai_core::id::{CompanyId, EmployeeId, TaskId};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;
use uuid::Uuid;

macro_rules! budget_id {
    ($($name:ident),*) => {$(
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(pub Uuid);
        impl $name {
            pub fn new() -> Self { Self(Uuid::now_v7()) }
        }
        impl Default for $name {
            fn default() -> Self { Self::new() }
        }
        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { self.0.fmt(f) }
        }
        impl FromStr for $name {
            type Err = uuid::Error;
            fn from_str(s: &str) -> Result<Self, Self::Err> { Uuid::parse_str(s).map(Self) }
        }
    )*};
}
budget_id!(CapId, ReservationId, IncidentId);

/// Whose budget: a whole company (`employee: None`) or one employee of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Scope {
    pub company: CompanyId,
    pub employee: Option<EmployeeId>,
}

impl Scope {
    pub fn company(company: CompanyId) -> Self {
        Self {
            company,
            employee: None,
        }
    }
    pub fn employee(company: CompanyId, employee: EmployeeId) -> Self {
        Self {
            company,
            employee: Some(employee),
        }
    }
    fn describe(&self) -> &'static str {
        if self.employee.is_some() {
            "the employee's"
        } else {
            "the company's"
        }
    }
}

/// Who asked for the model call. The owner's own chat is never blocked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    /// The owner is talking to the model right now (chat, a direct question).
    Owner,
    /// Anything nobody is watching: task runs, automations, delegations.
    Unattended,
}

impl Origin {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Owner => "owner",
            Self::Unattended => "unattended",
        }
    }
    pub(crate) fn parse(s: &str) -> BudgetResult<Self> {
        match s {
            "owner" => Ok(Self::Owner),
            "unattended" => Ok(Self::Unattended),
            o => Err(BudgetError::Corrupt(format!("unknown origin {o:?}"))),
        }
    }
}

/// A stored cap.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cap {
    pub id: CapId,
    pub scope: Scope,
    pub period: Period,
    pub limit: Limit,
    pub updated_at: DateTime<Utc>,
    pub updated_by: String,
}

/// A cap with the scope's usage in its current period. Units are micros for
/// money caps and tokens for token caps.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapReading {
    pub cap: Cap,
    pub span: Span,
    /// The cap in comparison units.
    pub cap_units: i64,
    /// Known recorded usage in the period (a lower bound when `unknown_requests > 0`).
    pub recorded: i64,
    /// Successful requests in the period whose cost (money) or token count
    /// (tokens) was not recorded.
    pub unknown_requests: u64,
    /// Held by open reservations (estimate minus what the run has recorded so far).
    pub held: i64,
    /// Open reservations whose estimate had no price (money caps only).
    pub held_unpriced: u64,
}

impl CapReading {
    pub fn used(&self) -> i64 {
        self.recorded.saturating_add(self.held)
    }
}

/// A reference to an incident a check opened or found already open.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct IncidentRef {
    pub id: IncidentId,
    /// True only for the check that recorded it: notify the owner once.
    pub newly_opened: bool,
}

/// Why a model call may not go ahead.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum BlockReason {
    /// The cap is reached, or this call's estimate would take usage past it.
    CapReached {
        cap_id: CapId,
        scope: Scope,
        period: Period,
        metric: Metric,
        cap_units: i64,
        used_units: i64,
        estimate_units: Option<i64>,
    },
    /// A money cap applies but some cost is unknown, and the company has not
    /// allowed unpriced usage.
    UnpricedUsage {
        cap_id: CapId,
        scope: Scope,
        period: Period,
    },
    /// The task passed the owner's check-in amount and waits for an answer.
    SpendCheckIn {
        task: TaskId,
        amount_micros: i64,
        /// Known spend when it asked: a lower bound if `unpriced_requests > 0`.
        spent_micros: i64,
        unpriced_requests: u64,
        /// The owner answered "keep paused".
        kept_paused: bool,
        /// True only for the check that asked: notify the owner once.
        newly_asked: bool,
    },
}

impl BlockReason {
    pub fn message(&self) -> String {
        match self {
            Self::CapReached {
                scope,
                period,
                metric,
                cap_units,
                used_units,
                estimate_units,
                ..
            } => {
                let base = format!(
                    "{} {} cap of {} is reached: {} used",
                    scope.describe(),
                    period.as_str(),
                    format_units(*metric, *cap_units),
                    format_units(*metric, *used_units)
                );
                match estimate_units {
                    Some(e) if used_units < cap_units => {
                        format!(
                            "{base}, and this call ({}) would exceed it",
                            format_units(*metric, *e)
                        )
                    }
                    _ => base,
                }
            }
            Self::UnpricedUsage { scope, period, .. } => format!(
                "{} {} money cap cannot be checked: some usage has no known price, \
                 and unpriced usage is not allowed for this company",
                scope.describe(),
                period.as_str()
            ),
            Self::SpendCheckIn {
                amount_micros,
                spent_micros,
                unpriced_requests,
                kept_paused,
                ..
            } => format!(
                "this task has spent {}{}; you asked to be told at {}; {}",
                if *unpriced_requests > 0 {
                    "at least "
                } else {
                    ""
                },
                format_micros(*spent_micros),
                format_micros(*amount_micros),
                if *kept_paused {
                    "you kept it paused"
                } else {
                    "it waits until you say whether to keep going"
                }
            ),
        }
    }
}

/// The gate's answer for one model call (or one run's reservation).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "decision", rename_all = "snake_case")]
pub enum Decision {
    Allow,
    /// Go ahead, but a cap is at `pct` percent or more (80 and up). With
    /// `owner_exempt`, the call would have been blocked if it were unattended.
    Warn {
        pct: u32,
        owner_exempt: bool,
        incidents: Vec<IncidentRef>,
    },
    /// Do not make the call. `resumes_at` is when the period resets; `None`
    /// when only the owner can unblock it (unpriced usage, a spend check-in).
    Block {
        reason: BlockReason,
        resumes_at: Option<DateTime<Utc>>,
        incidents: Vec<IncidentRef>,
    },
}

impl Decision {
    pub fn is_blocked(&self) -> bool {
        matches!(self, Self::Block { .. })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IncidentKind {
    /// 80% of a cap reached by unattended work.
    Warning,
    /// Unattended work stopped at the cap.
    HardStop,
    /// Unattended work stopped because a money cap could not be checked.
    Unpriced,
}

impl IncidentKind {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Warning => "warning",
            Self::HardStop => "hard_stop",
            Self::Unpriced => "unpriced",
        }
    }
    pub(crate) fn parse(s: &str) -> BudgetResult<Self> {
        match s {
            "warning" => Ok(Self::Warning),
            "hard_stop" => Ok(Self::HardStop),
            "unpriced" => Ok(Self::Unpriced),
            o => Err(BudgetError::Corrupt(format!("unknown incident kind {o:?}"))),
        }
    }
}

/// The owner's choice on an incident.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "choice", rename_all = "snake_case")]
pub enum Resolution {
    /// Set the cap to `new_limit` (above what is used) so work resumes.
    /// Valid for warnings and hard stops.
    RaiseAndResume { new_limit: Limit },
    /// Leave the work stopped until the period resets (hard stops), or until
    /// prices are known or unpriced usage is allowed (unpriced).
    KeepPaused,
    /// Acknowledge a warning. Valid for warnings only.
    Dismiss,
}

impl Resolution {
    pub(crate) fn as_str(&self) -> &'static str {
        match self {
            Self::RaiseAndResume { .. } => "raise_and_resume",
            Self::KeepPaused => "keep_paused",
            Self::Dismiss => "dismissed",
        }
    }
    pub(crate) fn allowed_for(&self, kind: IncidentKind) -> bool {
        matches!(
            (self, kind),
            (
                Self::RaiseAndResume { .. },
                IncidentKind::Warning | IncidentKind::HardStop
            ) | (
                Self::KeepPaused,
                IncidentKind::HardStop | IncidentKind::Unpriced
            ) | (Self::Dismiss, IncidentKind::Warning)
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResolutionKind {
    RaiseAndResume,
    KeepPaused,
    Dismissed,
}

impl ResolutionKind {
    pub(crate) fn parse(s: &str) -> BudgetResult<Self> {
        match s {
            "raise_and_resume" => Ok(Self::RaiseAndResume),
            "keep_paused" => Ok(Self::KeepPaused),
            "dismissed" => Ok(Self::Dismissed),
            o => Err(BudgetError::Corrupt(format!("unknown resolution {o:?}"))),
        }
    }
}

/// A recorded budget incident.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Incident {
    pub id: IncidentId,
    pub scope: Scope,
    pub kind: IncidentKind,
    pub period: Period,
    pub metric: Metric,
    pub span: Span,
    /// Stored cap amount (minor units or tokens) when the incident opened.
    pub cap_amount: i64,
    pub currency: Option<String>,
    /// Usage when it opened, in comparison units (micros or tokens).
    pub used_units: i64,
    pub opened_at: DateTime<Utc>,
    pub resolution: Option<ResolutionKind>,
    pub resolved_by: Option<String>,
    pub resolved_at: Option<DateTime<Utc>>,
    pub new_cap_amount: Option<i64>,
    pub note: Option<String>,
}

impl Incident {
    pub fn is_open(&self) -> bool {
        self.resolution.is_none()
    }
}

/// Everything the caller needs to write one audit log entry. This crate does
/// not write the audit log itself (that is `aai-security`'s). Pass the same
/// `Actor` to `AuditEntry` so the entry records the verified session.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AuditData {
    /// Dotted action name, e.g. `budget.incident.resolve`.
    pub action: String,
    pub resource_kind: String,
    pub resource_id: String,
    pub company_id: CompanyId,
    pub employee_id: Option<EmployeeId>,
    /// The verified human user who made the change.
    pub actor_id: String,
    /// The session it was made in.
    pub actor_session_id: String,
    pub at: DateTime<Utc>,
    /// One plain sentence for the log.
    pub summary: String,
    pub details: serde_json::Value,
}
