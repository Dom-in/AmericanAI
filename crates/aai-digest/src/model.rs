//! The values the digest returns. All of them serialise for the desktop
//! command layer; ids are the stored text ids, timestamps are UTC.

use chrono::{DateTime, Utc};
use serde::Serialize;

/// What kind of thing is waiting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AttentionKind {
    /// A tool call held for a human decision (`tool_approvals`, pending).
    ToolApproval,
    /// An automation run held at a step for the owner's decision
    /// (`automation_runs`, waiting_approval).
    AutomationApproval,
    /// A question an employee asked the owner (`employee_questions`, open).
    Question,
    /// A plan waiting for the owner's approval or answers (`planner_sessions`).
    PlanDecision,
    /// A delegation the main assistant only proposed (`assistant_proposals`, open).
    AssistantProposal,
    /// A message in the owner's comms inbox that has not been handled.
    InboxMessage,
    /// Finished work waiting for the owner's review (task status `reviewing`).
    Review,
    /// An agent run that failed recently and was not followed by another run.
    RunFailed,
    /// An agent run that reported a blocker.
    RunBlocked,
    /// An agent run with no usable model or resource.
    RunWaitingForResources,
    /// An agent run in a working status with no checkpoint for a while.
    RunStalled,
    TaskBlocked,
    TaskFailed,
    /// A notification that is neither read nor dismissed.
    Notification,
}

/// How urgent an item is. Lower sorts first. The rule, in full:
///
/// 1. [`Urgency::Decide`]: work is stopped until the owner decides (held
///    tool calls and automation steps, employees' questions, plans awaiting
///    approval or answers, inbox approval requests, escalations and review
///    requests).
/// 2. [`Urgency::Review`]: finished work waiting for review.
/// 3. [`Urgency::Broken`]: failed, blocked, starved or stalled runs; failed
///    or blocked tasks; critical notifications.
/// 4. [`Urgency::Message`]: other inbox messages and assistant proposals.
/// 5. [`Urgency::Info`]: every other unread notification.
///
/// Within a tier, higher [`AttentionItem::severity`] first, then the item
/// that has waited longest (`since` ascending), then by id so the order is
/// stable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Urgency {
    Decide,
    Review,
    Broken,
    Message,
    Info,
}

/// The screen an item opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Screen {
    /// The review queue, which also lists held tool calls.
    Reviews,
    /// Employees' questions to the owner.
    Questions,
    Task,
    /// One agent run.
    Run,
    /// One planning session.
    Planning,
    /// The main assistant; the id is the conversation.
    Assistant,
    /// A comms channel. The desktop has no channel route yet.
    Channel,
    /// The automations screen, which lists held runs at the top.
    Automations,
    /// The notification centre (title-bar bell). No route of its own.
    Notifications,
}

/// Where clicking an item goes: a screen, the id of the object on it, and
/// the desktop route when one exists (see `apps/desktop/src/app/routes.tsx`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LinkTarget {
    pub screen: Screen,
    pub id: String,
    pub route: Option<String>,
}

impl LinkTarget {
    pub fn new(screen: Screen, id: impl Into<String>) -> Self {
        let id = id.into();
        let route = match screen {
            Screen::Reviews => Some("/reviews".to_string()),
            Screen::Questions => Some("/questions".to_string()),
            Screen::Task => Some(format!("/tasks/{id}")),
            Screen::Run => Some(format!("/agents/{id}")),
            Screen::Planning => Some(format!("/planning/{id}")),
            Screen::Assistant => Some("/assistant".to_string()),
            Screen::Automations => Some("/automations".to_string()),
            Screen::Channel | Screen::Notifications => None,
        };
        Self { screen, id, route }
    }
}

/// A company or employee an item belongs to. The name is `None` when the
/// record no longer exists (ids in approvals, runs and notifications are
/// loose references that outlive what they name).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Named {
    pub id: String,
    pub name: Option<String>,
}

/// One thing that needs the owner.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AttentionItem {
    pub kind: AttentionKind,
    pub urgency: Urgency,
    /// 0 (none) to 3 (critical): approval risk, notification severity, or
    /// a fixed value per kind (documented in `attention.rs`).
    pub severity: u8,
    pub company: Option<Named>,
    pub employee: Option<Named>,
    pub title: String,
    /// A short recorded explanation (a failure reason, the inbox reason),
    /// never generated.
    pub detail: Option<String>,
    /// When the item started waiting, as recorded.
    pub since: DateTime<Utc>,
    pub link: LinkTarget,
}

/// A count read with a cap. When `capped` is true the real number is at
/// least `count` and the UI should show it as "count+".
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Count {
    pub count: u64,
    pub capped: bool,
}

impl Count {
    pub fn add(&mut self, other: Count) {
        self.count += other.count;
        self.capped |= other.capped;
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CompanyBadge {
    /// `None` collects items recorded without a company.
    pub company: Option<Named>,
    pub waiting_on_you: u64,
    pub unread_notifications: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EmployeeBadge {
    pub employee: Named,
    /// The employee's company, when the employee record still exists.
    pub company_id: Option<String>,
    pub waiting_on_you: u64,
}

/// Badge counts for navigation. "Waiting on you" counts decisions only:
/// held tool calls, employees' questions, reviews, plan decisions,
/// unhandled inbox messages and open assistant proposals. Failures are not counted here; they are in
/// [`AttentionItem`]s.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Badges {
    pub waiting_on_you: Count,
    pub unread_notifications: Count,
    pub unhandled_inbox: Count,
    /// Companies with at least one waiting item or unread notification,
    /// most waiting first.
    pub by_company: Vec<CompanyBadge>,
    /// Employees with at least one waiting item, most waiting first.
    pub by_employee: Vec<EmployeeBadge>,
    /// True when any source reached its cap, so per-company and
    /// per-employee numbers are lower bounds.
    pub capped: bool,
}

/// A task mentioned in the Today digest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TaskRef {
    pub task_id: String,
    pub title: Option<String>,
    pub company: Option<Named>,
    pub employee: Option<Named>,
    pub at: DateTime<Utc>,
    pub link: LinkTarget,
}

/// A counted list: `count` covers every match (up to the cap), `items`
/// holds at most the requested number of them, newest first.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Section<T> {
    pub count: Count,
    pub items: Vec<T>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewVerdict {
    Accepted,
    SentBack,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ReviewDecision {
    pub task: TaskRef,
    pub verdict: ReviewVerdict,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FailureSource {
    Task,
    Run,
}

/// A failure recorded today: a task that moved to `failed` or a run that
/// finished `failed`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Failure {
    pub source: FailureSource,
    pub title: String,
    /// The recorded reason or failure category, if any.
    pub detail: Option<String>,
    pub company: Option<Named>,
    pub employee: Option<Named>,
    pub at: DateTime<Utc>,
    pub link: LinkTarget,
}

/// Whether today's recorded usage carries prices.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Pricing {
    /// No model call was recorded.
    NoUsage,
    /// Every call has a recorded cost.
    Priced,
    /// Some calls have no recorded cost; the total covers the others only.
    PartlyPriced,
    /// No call has a recorded cost.
    Unpriced,
}

/// Spend from `model_usage` rows only. `cost_usd` is the sum of recorded
/// costs and is `None` when no call was priced; it is never estimated.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Spend {
    pub calls: Count,
    pub priced_calls: u64,
    pub unpriced_calls: u64,
    pub failed_calls: u64,
    pub cost_usd: Option<f64>,
    /// Sums over the calls that reported token counts; `None` if none did.
    pub input_tokens: Option<i64>,
    pub output_tokens: Option<i64>,
    pub pricing: Pricing,
    /// A ready-made label: "$1.23", "$1.23 + 4 unpriced calls",
    /// "unpriced (4 calls)", "no usage recorded".
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CompanySpend {
    /// `None` for calls not attributed to an employee of a company.
    pub company: Option<Named>,
    pub spend: Spend,
}

/// The owner's day, from recorded data only.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TodayDigest {
    pub date: chrono::NaiveDate,
    /// Offset from UTC, in minutes, the day was cut with.
    pub utc_offset_minutes: i32,
    /// The day as a UTC half-open range `[start, end)`.
    pub start: DateTime<Utc>,
    pub end: DateTime<Utc>,
    /// Decisions waiting on the owner right now (same rule as [`Badges`]).
    pub needs_you: Count,
    pub completed: Section<TaskRef>,
    pub started: Section<TaskRef>,
    pub blocked: Section<TaskRef>,
    pub reviews_decided: Section<ReviewDecision>,
    pub failures: Section<Failure>,
    pub spend: Spend,
    pub spend_by_company: Vec<CompanySpend>,
}
