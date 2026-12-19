//! Wake rules in the work loop (CR-15, `crates/aai-org/PAUSE_WIRING.md` §2).
//!
//! Each employee has wake rules (aai-org `WakeRules`, owner-set, defaults
//! when unset):
//!
//! * **runs at the same time**: [`AppCore::start_task_work`] lets an employee
//!   work on at most `max_concurrent_runs` tasks at once (default 1, the
//!   behaviour before wake rules existed);
//! * **wake on a timer** (off by default): [`AppCore::wake_pass`], run by a
//!   background tick, starts the employee's oldest assigned task every
//!   `timer_interval_minutes`;
//! * **rest between runs**: a timer wake waits `cooldown_seconds` after the
//!   employee's last run ended. Starts the owner asks for, retries and the
//!   continuation of a decided run are not delayed.
//!
//! A wake that is not admitted (cooldown, at capacity, held by a pause) is
//! tried again on a later pass, never dropped. A mention never wakes anyone:
//! nothing in the application starts work because of a mention, and
//! `coalesce_wakes` would refuse it if something tried.

use crate::AppCore;
use aai_core::CoreResult;
use aai_core::id::{CompanyId, EmployeeId, TaskId};
use aai_org::wake::{Admission, WakeRequest, WakeRules, WakeTrigger, admit, coalesce_wakes};
use aai_tasks::{TaskFilter, TaskStatus};
use chrono::{DateTime, Duration, Utc};
use serde::Serialize;
use std::collections::HashMap;

/// What one [`AppCore::wake_pass`] did.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct WakeReport {
    /// Tasks a timer wake started.
    pub started: Vec<TaskId>,
    /// Timer wakes that were due but not admitted, with the reason; tried
    /// again on a later pass.
    pub deferred: Vec<(EmployeeId, String)>,
}

impl AppCore {
    /// One pass of the wake timer at `now`: for every employee whose timer is
    /// on and due, start their oldest assigned task when the wake rules admit
    /// it. Does nothing while the emergency stop is engaged.
    pub async fn wake_pass(&self, now: DateTime<Utc>) -> CoreResult<WakeReport> {
        let mut report = WakeReport::default();
        if self.ensure_running().is_err() {
            return Ok(report);
        }
        for company in self.org.list_companies().await? {
            if self.ensure_company_running(company.id).await.is_err() {
                continue;
            }
            if let Err(e) = self.wake_company(company.id, now, &mut report).await {
                tracing::warn!(company = %company.id, error = %e, "wake timer pass failed");
            }
        }
        Ok(report)
    }

    async fn wake_company(
        &self,
        company: CompanyId,
        now: DateTime<Utc>,
        report: &mut WakeReport,
    ) -> CoreResult<()> {
        let mut rules: HashMap<EmployeeId, WakeRules> = HashMap::new();
        let mut requests = Vec::new();
        for e in self.org.list_employees(company, false).await? {
            let r = self.org.wake_rules(e.id).await?;
            if r.timer_enabled && self.timer_due(e.id, &r, now) {
                requests.push(WakeRequest {
                    employee_id: e.id,
                    task_id: None,
                    trigger: WakeTrigger::Timer,
                    requested_at: now,
                });
            }
            rules.insert(e.id, r);
        }
        let batch = coalesce_wakes(requests, |e| rules.get(&e).copied().unwrap_or_default());
        for (req, why) in batch.ignored {
            tracing::debug!(employee = %req.employee_id, reason = ?why, "wake ignored");
        }
        for wake in batch.wakes {
            let employee = wake.employee_id;
            let r = rules.get(&employee).copied().unwrap_or_default();
            match self.wake_employee(company, employee, &r, now).await {
                Ok(Some(task)) => {
                    self.work.note_timer_wake(employee, now);
                    report.started.push(task);
                }
                Ok(None) => self.work.note_timer_wake(employee, now),
                Err(why) => {
                    tracing::debug!(employee = %employee, reason = %why, "timer wake deferred");
                    report.deferred.push((employee, why));
                }
            }
        }
        Ok(())
    }

    /// The timer fires on the first pass after it is switched on, then every interval.
    fn timer_due(&self, employee: EmployeeId, rules: &WakeRules, now: DateTime<Utc>) -> bool {
        self.work.last_timer_wake(employee).is_none_or(|last| {
            now.signed_duration_since(last)
                >= Duration::minutes(i64::from(rules.timer_interval_minutes))
        })
    }

    /// `Ok(Some(task))` started, `Ok(None)` nothing to do, `Err(why)` not admitted now.
    async fn wake_employee(
        &self,
        company: CompanyId,
        employee: EmployeeId,
        rules: &WakeRules,
        now: DateTime<Utc>,
    ) -> Result<Option<TaskId>, String> {
        let running = self
            .work_running()
            .iter()
            .filter(|w| w.employee_id == Some(employee))
            .count() as u32;
        match admit(rules, running, self.work.last_ended(employee), now) {
            Admission::Start => {}
            Admission::Cooldown { until } => return Err(format!("resting until {until}")),
            Admission::AtCapacity { running, max } => {
                return Err(format!("already working on {running} of {max} tasks"));
            }
        }
        let mut filter = TaskFilter::default()
            .with_status(TaskStatus::Assigned)
            .with_assignee(employee);
        filter.company = Some(company);
        let mut tasks = self
            .tasks
            .list_tasks(&filter)
            .await
            .map_err(|e| e.to_string())?;
        tasks.retain(|t| !self.is_task_running(t.id));
        tasks.sort_by_key(|t| t.created_at);
        let Some(task) = tasks.first() else {
            return Ok(None);
        };
        self.start_task_work(task.id)
            .await
            .map(|w| Some(w.task_id))
            .map_err(|e| e.to_string())
    }
}
