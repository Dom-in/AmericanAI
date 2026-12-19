//! Incidents: failures, blocks and stops recorded in the event log.

use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IncidentKind {
    /// `agent_failed` event: a run ended in failure.
    AgentFailed,
    /// `emergency_stop` event.
    EmergencyStop,
    /// `agent_recovered` event: an interrupted run was found at startup.
    CrashRecovery,
    /// A `tool_executions` row left `uncertain`: started, outcome never confirmed.
    UncertainToolExecution,
    /// A task moved to `failed` (`task_status_history`).
    TaskFailed,
    /// `account_health_changed` event with status `unavailable`.
    AccountUnavailable,
    /// `workflow_failed` event.
    WorkflowFailed,
}

impl IncidentKind {
    pub fn label(self) -> &'static str {
        match self {
            IncidentKind::AgentFailed => "agent run failed",
            IncidentKind::EmergencyStop => "emergency stop",
            IncidentKind::CrashRecovery => "recovery after interruption",
            IncidentKind::UncertainToolExecution => "tool execution with unknown outcome",
            IncidentKind::TaskFailed => "task failed",
            IncidentKind::AccountUnavailable => "account unavailable",
            IncidentKind::WorkflowFailed => "workflow failed",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Incident {
    pub at: DateTime<Utc>,
    pub kind: IncidentKind,
    /// The recorded one-line description.
    pub summary: String,
    /// Recorded reason / error kind / failure category, when there is one.
    pub detail: Option<String>,
    pub company_id: Option<String>,
    pub employee_id: Option<String>,
    pub task_id: Option<String>,
    pub run_id: Option<String>,
    pub account_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IncidentList {
    /// Newest first.
    pub page: Paged<Incident>,
    /// Counts over the whole range, not just the page.
    pub by_kind: BTreeMap<IncidentKind, u64>,
}

/// Incidents in the range. Emergency stops and account outages are global and
/// are listed whatever the company / employee filter.
pub(crate) async fn incidents(
    pool: &SqlitePool,
    filter: &Filter,
    range: &TimeRange,
    page: Page,
) -> AnalyticsResult<IncidentList> {
    let company = filter.company.map(|c| c.to_string());
    let employee = filter.employee.map(|e| e.to_string());
    let matches = |c: Option<&str>, e: Option<&str>| {
        company.as_deref().is_none_or(|want| c == Some(want))
            && employee.as_deref().is_none_or(|want| e == Some(want))
    };
    let mut all: Vec<Incident> = Vec::new();

    let evs = events::fetch(
        pool,
        &[
            "agent_failed",
            "emergency_stop",
            "agent_recovered",
            "workflow_failed",
            KIND_HEALTH,
        ],
        Window::In(*range),
    )
    .await?;
    for e in &evs {
        let (kind, global) = match e.kind.as_str() {
            "agent_failed" => (IncidentKind::AgentFailed, false),
            "emergency_stop" => (IncidentKind::EmergencyStop, true),
            "agent_recovered" => (IncidentKind::CrashRecovery, false),
            "workflow_failed" => (IncidentKind::WorkflowFailed, false),
            _ => {
                if e.text("/status") != Some("unavailable") {
                    continue;
                }
                (IncidentKind::AccountUnavailable, true)
            }
        };
        let c = e.text("/company_id");
        let emp = e.text("/employee_id");
        if !global && !matches(c, emp) {
            continue;
        }
        let detail = match kind {
            IncidentKind::AccountUnavailable => e.text("/error_kind").map(str::to_string),
            IncidentKind::CrashRecovery => e
                .payload
                .get("uncertain_operations")
                .and_then(serde_json::Value::as_u64)
                .map(|n| format!("{n} operation(s) with unknown outcome")),
            _ => e
                .text("/reason")
                .or_else(|| e.text("/error"))
                .map(str::to_string),
        };
        all.push(Incident {
            at: e.at,
            kind,
            summary: e.summary.clone(),
            detail,
            company_id: c.map(str::to_string),
            employee_id: emp.map(str::to_string),
            task_id: e.text("/task_id").map(str::to_string),
            run_id: e.text("/run_id").map(str::to_string),
            account_id: e.text("/account_id").map(str::to_string),
        });
    }

    let mut sql = Sql::new(
        "SELECT x.started_at, x.tool, x.effect, x.run_id, r.employee_id, r.company_id, r.task_id
         FROM tool_executions x JOIN agent_runs r ON r.id = x.run_id
         WHERE x.status = 'uncertain'",
    );
    sql.push_bind("AND x.started_at >= ?", range.start_text());
    sql.push_bind("AND x.started_at < ?", range.end_text());
    for r in &sql.fetch_all(pool).await? {
        let c = get_opt_string(r, "company_id")?;
        let emp = get_string(r, "employee_id")?;
        if !matches(c.as_deref(), Some(&emp)) {
            continue;
        }
        let tool = get_string(r, "tool")?;
        all.push(Incident {
            at: get_ts(r, "started_at", "tool_executions")?,
            kind: IncidentKind::UncertainToolExecution,
            summary: format!("Tool \"{tool}\" was started and its outcome was never confirmed"),
            detail: Some(format!("effect: {}", get_string(r, "effect")?)),
            company_id: c,
            employee_id: Some(emp),
            task_id: get_opt_string(r, "task_id")?,
            run_id: Some(get_string(r, "run_id")?),
            account_id: None,
        });
    }

    let mut sql = Sql::new(
        "SELECT h.at, h.task_id, h.company_id, h.reason, h.failure_category, t.title, t.assignee_id
         FROM task_status_history h LEFT JOIN tasks t ON t.id = h.task_id
         WHERE h.to_status = 'failed'",
    );
    sql.push_bind("AND h.at >= ?", range.start_text());
    sql.push_bind("AND h.at < ?", range.end_text());
    if let Some(c) = &company {
        sql.push_bind("AND h.company_id = ?", c.clone());
    }
    for r in &sql.fetch_all(pool).await? {
        let c = get_string(r, "company_id")?;
        let emp = get_opt_string(r, "assignee_id")?;
        if !matches(Some(&c), emp.as_deref()) {
            continue;
        }
        let title = get_opt_string(r, "title")?.unwrap_or_else(|| "(deleted task)".to_string());
        let reason = get_opt_string(r, "reason")?;
        let category = get_opt_string(r, "failure_category")?;
        let detail = match (category, reason) {
            (Some(c), Some(r)) => Some(format!("{c}: {r}")),
            (Some(x), None) | (None, Some(x)) => Some(x),
            (None, None) => None,
        };
        all.push(Incident {
            at: get_ts(r, "at", "task_status_history")?,
            kind: IncidentKind::TaskFailed,
            summary: format!("Task \"{title}\" failed"),
            detail,
            company_id: Some(c),
            employee_id: emp,
            task_id: Some(get_string(r, "task_id")?),
            run_id: None,
            account_id: None,
        });
    }

    all.sort_by(|a, b| b.at.cmp(&a.at).then_with(|| a.kind.cmp(&b.kind)));
    let mut by_kind: BTreeMap<IncidentKind, u64> = BTreeMap::new();
    for i in &all {
        *by_kind.entry(i.kind).or_default() += 1;
    }
    let total = all.len() as u64;
    let items = all
        .into_iter()
        .skip(page.offset as usize)
        .take(page.limit as usize)
        .collect();
    Ok(IncidentList {
        page: Paged { items, total, page },
        by_kind,
    })
}
