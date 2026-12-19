//! The health API the Automations screen reads, and the decisions people take
//! on it (acknowledging incidents, company model-run caps).

use super::AutomationService;
use crate::error::{AutomationError, AutomationResult};
use crate::health::{
    AutomationHealth, CheckHealth, CompanyModelRuns, HealthStatus, HealthSummary, HumanActor,
    Incident, ModelRunUsage,
};
use crate::health_store::HealthRow;
use crate::ids::{IncidentId, WorkflowId};
use crate::model::Workflow;
use crate::store::WorkflowFilter;
use aai_core::id::CompanyId;
use std::collections::BTreeMap;

/// Most incidents listed per call.
const MAX_INCIDENTS: u32 = 500;

fn status_of(
    enabled: bool,
    row: &HealthRow,
    check: Option<&CheckHealth>,
    open: &[Incident],
    attention_after: u32,
) -> HealthStatus {
    if !enabled {
        return HealthStatus::Paused;
    }
    let failing = row
        .failure_streak
        .max(check.map_or(0, |c| c.consecutive_failures));
    let all_acknowledged = !open.is_empty() && open.iter().all(|i| i.acknowledged_at.is_some());
    if failing >= attention_after.max(1) && !all_acknowledged {
        HealthStatus::NeedsAttention
    } else if failing > 0 {
        HealthStatus::Failing
    } else if row.last_success_at.is_none() && row.last_failure_at.is_none() {
        HealthStatus::New
    } else {
        HealthStatus::Healthy
    }
}

impl AutomationService {
    async fn usage_of_workflow(&self, wf: &Workflow) -> AutomationResult<Option<ModelRunUsage>> {
        if !self.uses_model(wf) {
            return Ok(None);
        }
        let (since, resets_at) = self.day_window(self.now());
        Ok(Some(ModelRunUsage {
            today: self
                .inner
                .gates
                .model_runs_of_workflow(wf.id, since)
                .await?,
            limit: self.automation_cap(wf),
            resets_at,
        }))
    }

    async fn health_of(
        &self,
        wf: &Workflow,
        row: HealthRow,
        open: Vec<Incident>,
    ) -> AutomationResult<AutomationHealth> {
        let check = match &wf.spec.pre_check {
            Some(_) => Some(self.inner.gates.check_state(wf.id).await?.health.unwrap_or(
                CheckHealth {
                    last_checked_at: None,
                    last_outcome: None,
                    last_error: None,
                    consecutive_failures: 0,
                    backoff_until: None,
                },
            )),
            None => None,
        };
        let status = status_of(
            wf.spec.enabled,
            &row,
            check.as_ref(),
            &open,
            self.inner.config.attention_after_failures,
        );
        Ok(AutomationHealth {
            workflow_id: wf.id,
            workflow_name: wf.spec.name.clone(),
            company: wf.spec.company,
            enabled: wf.spec.enabled,
            status,
            failure_streak: row.failure_streak,
            last_success_at: row.last_success_at,
            last_failure_at: row.last_failure_at,
            last_error: row.last_error,
            last_skip_at: row.last_skip_at,
            last_skip_reason: row.last_skip_reason,
            check,
            model_runs: self.usage_of_workflow(wf).await?,
            preferred_model: wf.spec.preferred_model.clone(),
            open_incidents: open,
        })
    }

    /// Health of one automation.
    pub async fn health(&self, id: WorkflowId) -> AutomationResult<AutomationHealth> {
        let wf = self.get(id).await?;
        let row = self.inner.health.health(id).await?.unwrap_or_default();
        let open = self
            .inner
            .health
            .incidents(Some(id), true, MAX_INCIDENTS)
            .await?;
        self.health_of(&wf, row, open).await
    }

    /// Health of every automation (of one company, when given), with counts
    /// for badges and each company's model runs today.
    pub async fn health_summary(
        &self,
        company: Option<CompanyId>,
    ) -> AutomationResult<HealthSummary> {
        let workflows = self
            .store()
            .list_workflows(&WorkflowFilter {
                company,
                ..WorkflowFilter::default()
            })
            .await?;
        let mut rows: BTreeMap<WorkflowId, HealthRow> =
            self.inner.health.all_health().await?.into_iter().collect();
        let mut open: BTreeMap<WorkflowId, Vec<Incident>> = BTreeMap::new();
        for incident in self
            .inner
            .health
            .incidents(None, true, MAX_INCIDENTS)
            .await?
        {
            open.entry(incident.workflow_id).or_default().push(incident);
        }

        let mut summary = HealthSummary {
            automations: Vec::with_capacity(workflows.len()),
            needs_attention: 0,
            failing: 0,
            paused: 0,
            open_incidents: 0,
            unacknowledged_incidents: 0,
            companies: Vec::new(),
        };
        let mut companies = std::collections::BTreeSet::new();
        for wf in &workflows {
            let health = self
                .health_of(
                    wf,
                    rows.remove(&wf.id).unwrap_or_default(),
                    open.remove(&wf.id).unwrap_or_default(),
                )
                .await?;
            match health.status {
                HealthStatus::NeedsAttention => summary.needs_attention += 1,
                HealthStatus::Failing => summary.failing += 1,
                HealthStatus::Paused => summary.paused += 1,
                HealthStatus::New | HealthStatus::Healthy => {}
            }
            let n = u32::try_from(health.open_incidents.len()).unwrap_or(u32::MAX);
            summary.open_incidents = summary.open_incidents.saturating_add(n);
            summary.unacknowledged_incidents = summary.unacknowledged_incidents.saturating_add(
                u32::try_from(
                    health
                        .open_incidents
                        .iter()
                        .filter(|i| i.acknowledged_at.is_none())
                        .count(),
                )
                .unwrap_or(u32::MAX),
            );
            if let Some(c) = wf.spec.company {
                companies.insert(c);
            }
            summary.automations.push(health);
        }
        for c in companies {
            summary.companies.push(CompanyModelRuns {
                company: c,
                usage: self.company_model_runs(c).await?,
            });
        }
        Ok(summary)
    }

    /// Incidents, most recently seen first: of one automation or all, open
    /// only or including resolved ones. At most `limit` (1..=500).
    pub async fn incidents(
        &self,
        workflow: Option<WorkflowId>,
        open_only: bool,
        limit: u32,
    ) -> AutomationResult<Vec<Incident>> {
        self.inner
            .health
            .incidents(workflow, open_only, limit.min(MAX_INCIDENTS))
            .await
    }

    /// A person acknowledges an open incident: it stops counting as needing
    /// attention but stays listed until a successful run resolves it.
    pub async fn acknowledge_incident(
        &self,
        id: IncidentId,
        by: &HumanActor,
    ) -> AutomationResult<Incident> {
        if !self
            .inner
            .health
            .acknowledge(id, by.name(), self.now())
            .await?
        {
            return match self.inner.health.incident(id).await? {
                Some(_) => Err(AutomationError::Conflict(format!(
                    "incident {id} is already resolved"
                ))),
                None => Err(AutomationError::not_found("incident", id)),
            };
        }
        self.inner
            .health
            .incident(id)
            .await?
            .ok_or_else(|| AutomationError::not_found("incident", id))
    }

    /// Model runs a company's automations started today, against its cap.
    pub async fn company_model_runs(&self, company: CompanyId) -> AutomationResult<ModelRunUsage> {
        let (since, resets_at) = self.day_window(self.now());
        Ok(ModelRunUsage {
            today: self
                .inner
                .gates
                .model_runs_of_company(company, since)
                .await?,
            limit: self.company_cap_of(company).await?,
            resets_at,
        })
    }

    /// Set a company's daily cap on model runs across its automations.
    /// `Some(Some(n))`: at most `n`; `Some(None)`: no cap; `None`: back to the
    /// engine default (`EngineConfig::default_company_max_model_runs_per_day`).
    pub async fn set_company_model_cap(
        &self,
        company: CompanyId,
        cap: Option<Option<u32>>,
    ) -> AutomationResult<ModelRunUsage> {
        self.inner
            .gates
            .set_company_cap(company, cap, self.now())
            .await?;
        self.company_model_runs(company).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;

    fn incident(acknowledged: bool) -> Incident {
        Incident {
            id: IncidentId::new(),
            workflow_id: WorkflowId::new(),
            fingerprint: "f".into(),
            signature: "s".into(),
            failed_step: None,
            last_error: "e".into(),
            occurrences: 3,
            first_seen_at: Utc::now(),
            last_seen_at: Utc::now(),
            last_run_id: None,
            acknowledged_at: acknowledged.then(Utc::now),
            acknowledged_by: acknowledged.then(|| "Dana".to_string()),
            occurrences_since_ack: 0,
            resolved_at: None,
        }
    }

    #[test]
    fn status_follows_streak_threshold_and_acknowledgement() {
        let mut row = HealthRow::default();
        assert_eq!(status_of(true, &row, None, &[], 3), HealthStatus::New);
        assert_eq!(status_of(false, &row, None, &[], 3), HealthStatus::Paused);
        row.last_success_at = Some(Utc::now());
        assert_eq!(status_of(true, &row, None, &[], 3), HealthStatus::Healthy);
        row.failure_streak = 2;
        let open = [incident(false)];
        assert_eq!(status_of(true, &row, None, &open, 3), HealthStatus::Failing);
        row.failure_streak = 3;
        assert_eq!(
            status_of(true, &row, None, &open, 3),
            HealthStatus::NeedsAttention
        );
        let acked = [incident(true)];
        assert_eq!(
            status_of(true, &row, None, &acked, 3),
            HealthStatus::Failing,
            "an acknowledged incident no longer needs attention"
        );
        let mixed = [incident(true), incident(false)];
        assert_eq!(
            status_of(true, &row, None, &mixed, 3),
            HealthStatus::NeedsAttention
        );
    }
}
