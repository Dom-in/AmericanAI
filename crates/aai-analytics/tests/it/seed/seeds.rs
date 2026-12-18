//! Builders for seeded task and usage rows.

use super::*;

#[derive(Clone)]
pub struct TaskSeed {
    pub title: String,
    pub status: String,
    pub priority: String,
    pub project: Option<ProjectId>,
    pub parent: Option<TaskId>,
    pub department: Option<DepartmentId>,
    pub assignee: Option<EmployeeId>,
    pub effort: Option<f64>,
    pub budget_usd: Option<f64>,
    pub kind: Option<String>,
    pub deadline: Option<DateTime<Utc>>,
    pub created: DateTime<Utc>,
    pub started: Option<DateTime<Utc>>,
    pub completed: Option<DateTime<Utc>>,
    pub status_changed: Option<DateTime<Utc>>,
    pub reason: Option<String>,
    pub milestone: Option<String>,
}

impl TaskSeed {
    pub fn new(title: &str, status: &str) -> Self {
        Self {
            title: title.to_string(),
            status: status.to_string(),
            priority: "normal".to_string(),
            project: None,
            parent: None,
            department: None,
            assignee: None,
            effort: None,
            budget_usd: None,
            kind: None,
            deadline: None,
            created: at("2026-03-01T09:00:00Z"),
            started: None,
            completed: None,
            status_changed: None,
            reason: None,
            milestone: None,
        }
    }

    pub fn project(mut self, p: ProjectId) -> Self {
        self.project = Some(p);
        self
    }

    pub fn assignee(mut self, e: EmployeeId) -> Self {
        self.assignee = Some(e);
        self
    }

    pub fn created(mut self, when: &str) -> Self {
        self.created = at(when);
        self
    }

    pub fn started(mut self, when: &str) -> Self {
        self.started = Some(at(when));
        self
    }

    pub fn completed(mut self, when: &str) -> Self {
        self.completed = Some(at(when));
        self
    }

    pub fn deadline(mut self, when: &str) -> Self {
        self.deadline = Some(at(when));
        self
    }

    pub fn effort(mut self, e: f64) -> Self {
        self.effort = Some(e);
        self
    }
}

#[derive(Clone)]
pub struct UsageSeed {
    pub at: DateTime<Utc>,
    pub account: AccountId,
    pub model: String,
    pub employee: Option<EmployeeId>,
    pub task: Option<TaskId>,
    /// (input, output)
    pub tokens: Option<(i64, i64)>,
    pub cost: Option<f64>,
    pub latency_ms: i64,
    pub error: Option<String>,
}

impl UsageSeed {
    /// A successful request with known tokens and cost.
    pub fn ok(account: AccountId, when: &str, cost: f64) -> Self {
        Self {
            at: at(when),
            account,
            model: "model-a".to_string(),
            employee: None,
            task: None,
            tokens: Some((1000, 200)),
            cost: Some(cost),
            latency_ms: 500,
            error: None,
        }
    }

    /// A successful request whose cost (pricing) is unknown.
    pub fn unpriced(account: AccountId, when: &str) -> Self {
        Self {
            cost: None,
            ..Self::ok(account, when, 0.0)
        }
    }

    /// A failed request: no tokens, no cost.
    pub fn failed(account: AccountId, when: &str, kind: &str) -> Self {
        Self {
            tokens: None,
            cost: None,
            error: Some(kind.to_string()),
            ..Self::ok(account, when, 0.0)
        }
    }

    pub fn employee(mut self, e: EmployeeId) -> Self {
        self.employee = Some(e);
        self
    }

    pub fn task(mut self, t: TaskId) -> Self {
        self.task = Some(t);
        self
    }

    pub fn model(mut self, m: &str) -> Self {
        self.model = m.to_string();
        self
    }

    pub fn latency(mut self, ms: i64) -> Self {
        self.latency_ms = ms;
        self
    }
}
