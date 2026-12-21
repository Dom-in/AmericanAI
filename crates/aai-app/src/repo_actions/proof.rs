//! Using a real run as proof for one acceptance criterion of its task.

use crate::AppCore;
use aai_core::{CoreError, CoreResult};
use aai_projectkit::actions::{ActionKind, ActionRun, RunStatus, tree_state};
use aai_security::{Action, Actor, AuditEntry, AuditOutcome, Resource};
use aai_tasks::{Evidence, EvidenceKind, Task, TaskResult};
use serde_json::json;
use std::path::Path;
use uuid::Uuid;

/// Evidence made from a run points back to it with this prefix.
const PROOF_PREFIX: &str = "repo-action-run:";

impl AppCore {
    /// Record a finished run as passing evidence for criterion number
    /// `criterion` (from 0) of the task it ran for. A person decides that the
    /// run proves the criterion; the facts in the evidence come from the run.
    ///
    /// Refused unless the run ended with exit code 0 in the task's own
    /// folder and the files there are still the ones it ran with.
    pub async fn repo_action_use_as_proof(
        &self,
        actor: &Actor,
        run_id: Uuid,
        criterion: u32,
    ) -> CoreResult<ActionRun> {
        if actor.human().is_none() {
            return Err(CoreError::PermissionDenied(
                "only a signed-in person decides what a run proves".into(),
            ));
        }
        let run = self.repo_action_run_visible(actor, run_id).await?;
        let no = |why: &str| Err(CoreError::Invalid(why.to_string()));
        let Some(task_id) = run.task_id else {
            return no("this run was not made in a task's folder, so it says nothing about a task");
        };
        if !run.kind.can_be_proof() {
            return no("setting up a folder or running a server does not prove a criterion");
        }
        if run.status != RunStatus::Passed {
            return no("only a run that ended without an error can be proof");
        }
        let task = self.tasks.get_task(task_id).await?;
        let index = criterion as usize;
        if index >= task.spec.acceptance_criteria.len() {
            return Err(CoreError::Invalid(format!(
                "the task has no acceptance criterion #{}",
                index + 1
            )));
        }
        let Some(digest) = &run.tree_digest else {
            return no(
                "files changed while this ran, so it is unclear what was checked; run it again",
            );
        };
        let repo = self.git.get_repository(run.repository_id).await?;
        let Some(head) = run.head_commit.as_deref() else {
            return no("it is unclear which commit this run was compared with; run it again");
        };
        let now = tree_state(&super::clone_of(&repo)?, Path::new(&run.folder), head).await?;
        if now.all.as_ref() != Some(digest) {
            return Err(CoreError::Conflict(
                "the work changed after this run; run it again and use the new result".into(),
            ));
        }

        let kind = match run.kind {
            ActionKind::Test => EvidenceKind::Test,
            _ => EvidenceKind::Measurement,
        };
        self.record_run_proof(
            actor,
            &task,
            RunProof {
                criterion: index,
                kind,
                description: describe(&run),
                reference: format!("{PROOF_PREFIX}{run_id}"),
                details: json!({
                    "repo_action": "use_as_proof",
                    "run": run_id.to_string(),
                    "criterion": index,
                    "sha256": run.sha256,
                }),
            },
        )
        .await?;
        let store = self.repo_action_store();
        store.mark_proof(run_id, criterion, aai_core::now()).await?;
        Ok(store.run(run_id).await?)
    }

    /// Store a person's decision that a run proves a criterion of `task`:
    /// authorised, audited, and as evidence that points back to the run. The
    /// caller has checked the run and that the criterion exists.
    pub(crate) async fn record_run_proof(
        &self,
        actor: &Actor,
        task: &Task,
        proof: RunProof,
    ) -> CoreResult<()> {
        let resource = Resource::Task {
            company: task.company,
            task: Some(task.id),
        };
        self.security
            .require_and_record(actor, Action::TaskUpdate, &resource, proof.details.clone())
            .await?;
        let evidence = Evidence {
            criterion_index: Some(proof.criterion),
            kind: proof.kind,
            description: proof.description,
            passed: true,
            verified_by: None,
            reference: Some(proof.reference),
        };
        let result = TaskResult {
            evidence: vec![evidence],
            ..TaskResult::default()
        };
        if let Err(e) = self.owner_tasks().record_result(task.id, result).await {
            let entry = AuditEntry::new(actor, Action::TaskUpdate, &resource, AuditOutcome::Failed)
                .with_reason(e.to_string())
                .with_details(proof.details);
            if let Err(audit) = self.security.audit().record(entry).await {
                tracing::error!(error = %audit, "could not record that a run was not used as proof");
            }
            return Err(e.into());
        }
        Ok(())
    }
}

/// A run used as proof, as [`AppCore::record_run_proof`] stores it.
pub(crate) struct RunProof {
    pub criterion: usize,
    pub kind: EvidenceKind,
    pub description: String,
    pub reference: String,
    /// For the security log.
    pub details: serde_json::Value,
}

/// Facts of the run only.
fn describe(run: &ActionRun) -> String {
    let took = run
        .finished_at
        .map(|f| format!(" after {} s", (f - run.started_at).num_seconds().max(0)))
        .unwrap_or_default();
    let commit: String = run
        .head_commit
        .as_deref()
        .unwrap_or_default()
        .chars()
        .take(10)
        .collect();
    let changes = if run.uncommitted {
        " with uncommitted changes"
    } else {
        ""
    };
    format!(
        "\"{}\" ended with exit code 0{took}, on commit {commit}{changes}. Command: {}",
        run.name,
        run.command.lines().next().unwrap_or_default()
    )
}
