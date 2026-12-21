//! A job with its measured state: which proofs are met and by what, what it
//! has cost, what is open and what waits for the owner. Everything is read
//! from the records; there is no percentage and no self-reported progress.

use super::store::{CheckIn, OutcomeFigures, OutcomeJob, OutcomeStatus};
use crate::AppCore;
use aai_core::CoreResult;
use aai_core::id::CompanyId;
use aai_tasks::verification::unverified_criteria;
use aai_tasks::{CriterionProblem, EvidenceKind, Task, TaskStatus};
use serde::Serialize;

/// Check-ins shown with a job.
const CHECK_INS_SHOWN: i64 = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CriterionState {
    Met,
    NoProof,
    Failing,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CriterionProof {
    pub kind: EvidenceKind,
    pub description: String,
    pub passed: bool,
    pub reference: Option<String>,
}

/// One proof-of-done line and what speaks for it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CriterionView {
    pub text: String,
    pub state: CriterionState,
    pub proof: Vec<CriterionProof>,
}

/// A job with its measured state.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct OutcomeView {
    #[serde(flatten)]
    pub job: OutcomeJob,
    pub employee_name: String,
    #[serde(flatten)]
    pub figures: OutcomeFigures,
    pub criteria_state: Vec<CriterionView>,
    /// Where the job's task stands; `None` before the start.
    pub task_status: Option<TaskStatus>,
    /// Someone is working on it right now.
    pub working: bool,
    /// The deadline has passed and the job is not finished.
    pub overdue: bool,
    /// Newest first.
    pub check_ins: Vec<CheckIn>,
}

fn criteria_of(job: &OutcomeJob, task: Option<&Task>) -> Vec<CriterionView> {
    let Some(task) = task else {
        return job
            .criteria
            .iter()
            .map(|c| CriterionView {
                text: c.clone(),
                state: CriterionState::NoProof,
                proof: Vec::new(),
            })
            .collect();
    };
    let open = unverified_criteria(&task.spec, task.result.as_ref());
    task.spec
        .acceptance_criteria
        .iter()
        .enumerate()
        .map(|(i, text)| CriterionView {
            text: text.clone(),
            state: match open.iter().find(|u| u.index == i).map(|u| u.problem) {
                None => CriterionState::Met,
                Some(CriterionProblem::NoEvidence) => CriterionState::NoProof,
                Some(CriterionProblem::FailingEvidence) => CriterionState::Failing,
            },
            proof: task
                .result
                .iter()
                .flat_map(|r| &r.evidence)
                .filter(|e| e.criterion_index == Some(i))
                .map(|e| CriterionProof {
                    kind: e.kind,
                    description: e.description.clone(),
                    passed: e.passed,
                    reference: e.reference.clone(),
                })
                .collect(),
        })
        .collect()
}

impl AppCore {
    /// A company's jobs, newest first.
    pub async fn outcome_jobs(&self, company: CompanyId) -> CoreResult<Vec<OutcomeView>> {
        self.org.get_company(company).await?;
        let mut out = Vec::new();
        for job in self.outcome_store().of_company(company).await? {
            out.push(self.outcome_view(job).await?);
        }
        Ok(out)
    }

    pub(super) async fn outcome_by_id(&self, id: &str) -> CoreResult<OutcomeView> {
        self.outcome_view(self.outcome_store().get(id).await?).await
    }

    pub(super) async fn outcome_view(&self, job: OutcomeJob) -> CoreResult<OutcomeView> {
        let store = self.outcome_store();
        let task = match job.task_id {
            Some(t) => Some(self.tasks.get_task(t).await?),
            None => None,
        };
        let criteria_state = criteria_of(&job, task.as_ref());
        let count = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
        let met = criteria_state
            .iter()
            .filter(|c| c.state == CriterionState::Met)
            .count();
        let mut figures = OutcomeFigures {
            met: count(met),
            total: count(criteria_state.len()),
            ..Default::default()
        };
        let mut working = false;
        if let Some(root) = job.task_id {
            let spend = store.spend(root).await?;
            figures.spent_micros = spend.micros;
            figures.unpriced_requests = spend.unpriced;
            (figures.open_tasks, figures.waiting_approvals) = store.open_work(root).await?;
            working = store
                .tree(root)
                .await?
                .into_iter()
                .any(|t| self.is_task_running(t));
        }
        Ok(OutcomeView {
            employee_name: self.org.get_employee(job.employee_id).await?.name,
            figures,
            criteria_state,
            task_status: task.map(|t| t.status),
            working,
            overdue: matches!(job.status, OutcomeStatus::Active | OutcomeStatus::Paused)
                && job.deadline <= aai_core::now(),
            check_ins: store.check_ins(&job.id, CHECK_INS_SHOWN).await?,
            job,
        })
    }
}
