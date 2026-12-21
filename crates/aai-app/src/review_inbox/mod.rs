//! The review inbox (FG-06): one list of everything waiting on the owner
//! (held tool calls, including calls a grant check sent to a person, and
//! handed-in work with its run report and file changes), ranked by the
//! deterministic score in [`aai_digest::review_risk`], with what the owner
//! has already looked at.
//!
//! Nothing here decides. Approving or completing through the inbox first
//! checks that the item is still what the owner saw (its fingerprint), then
//! calls the same [`AppCore::approve_tool_call`] and
//! [`AppCore::review_complete`] the Reviews screen always used: the security
//! service authorises the human, refuses employees (including the one who
//! asked) and records the decision in the audit trail.

mod facts;
mod outside;
mod seen;

use crate::AppCore;
use crate::reviews::CriterionVerdict;
use crate::views::{ApprovalView, TaskView};
use crate::work::ApprovalOutcome;
use aai_core::id::{CompanyId, RunId, TaskId};
use aai_core::{CoreError, CoreResult};
use aai_digest::review_risk::{self, PathKind, ReviewFacts, RiskRank, TestEvidence};
use aai_security::Actor;
use aai_tasks::Task;
use aai_tools::{ApprovalId, GrantAction};
use aai_undo::{ChangeKind, Diff, RunChanges, UndoError};
use chrono::{DateTime, Utc};
use outside::Outside;
use serde::Serialize;
use serde_json::json;
use std::collections::HashMap;

pub use seen::{SeenRow, SeenStore};

/// Runs of one task whose changes are read; older runs are rare and are
/// reported as left out rather than read without bound.
const MAX_RUNS_PER_TASK: usize = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum InboxKind {
    /// A held tool call (`tool_approvals`, pending).
    ToolApproval,
    /// Handed-in work waiting for review (task status `reviewing`).
    WorkReview,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SeenState {
    Unseen,
    Seen,
    /// Seen, but the item has changed since: look again before deciding.
    ChangedSinceSeen,
}

/// One changed file, from the run's undo snapshots or, when an outside agent
/// did the work, from git.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DiffFile {
    pub run_id: RunId,
    pub path: String,
    pub kind: ChangeKind,
    /// Lines added plus removed; `None` for binary or oversized files.
    pub lines_changed: Option<u64>,
    pub sensitive: Option<PathKind>,
    /// The change itself, for a file without a snapshot; `None` means that
    /// it is in the run's undo record.
    pub diff: Option<Diff>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct DiffSummary {
    pub files: Vec<DiffFile>,
    /// Over the measured files; `None` when none could be measured.
    pub lines_changed: Option<u64>,
    pub unmeasured_files: usize,
    /// What an outside agent changed could not all be read, so there may be
    /// more than `files`.
    pub files_unknown: bool,
    /// Files too large to compare by content: a later change to them that
    /// keeps their size and time is not noticed.
    pub files_by_size: usize,
}

/// The parts of the latest run's report that rank and explain the item.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ReportSummary {
    pub run_id: RunId,
    pub checks_passed: usize,
    pub checks_failed: usize,
    pub checks_unknown: usize,
    pub tests_recorded: bool,
    pub files_recorded: usize,
    /// Quotes of the employee's claims the record contradicts.
    pub contradicted_claims: Vec<String>,
    pub unsupported_claims: usize,
    pub unconfirmed_calls: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct InboxItem {
    /// `approval:<id>` or `task:<id>`.
    pub key: String,
    pub kind: InboxKind,
    pub title: String,
    pub since: DateTime<Utc>,
    pub approval: Option<ApprovalView>,
    pub review: Option<TaskView>,
    pub diff: DiffSummary,
    pub report: Option<ReportSummary>,
    pub risk: RiskRank,
    /// Pass back when deciding; a different current value means the item
    /// changed and the decision is refused.
    pub fingerprint: String,
    pub seen: SeenState,
    pub seen_at: Option<DateTime<Utc>>,
    /// Records that could not be read for this item (shown, never hidden).
    pub problems: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ReviewInbox {
    /// Highest risk score first, then whoever waited longest.
    pub items: Vec<InboxItem>,
    pub unseen: usize,
    pub changed_since_seen: usize,
}

/// What an item is built from before it is ranked.
struct Built {
    diff: DiffSummary,
    report: Option<ReportSummary>,
    facts: ReviewFacts,
    fingerprint: String,
    problems: Vec<String>,
}

impl AppCore {
    fn review_seen(&self) -> SeenStore {
        SeenStore::new(self.db.pool().clone())
    }

    /// Everything waiting on the owner, ranked. `actor` is the signed-in
    /// person whose "seen" marks are shown; items they may not view
    /// (`approval.view`, `task.view` in the item's company) are left out.
    pub async fn review_inbox(
        &self,
        actor: &Actor,
        company: Option<CompanyId>,
    ) -> CoreResult<ReviewInbox> {
        let user = seen_user(actor)?;
        let seen = self.review_seen().for_user(&user).await?;
        let mut items = Vec::new();
        for view in self.approvals_pending_for(actor, company).await? {
            let built = self.build_approval(&view).await?;
            let key = approval_key(view.request.id);
            let (title, since) = (view.request.summary.clone(), view.request.created_at);
            items.push(
                item(key, InboxKind::ToolApproval, title, since, built, &seen).with_approval(view),
            );
        }
        for view in self.reviews_pending_for(actor, company).await? {
            let built = self.build_review(&view).await?;
            let task = &view.detail.task;
            let key = task_key(task.id);
            let (title, since) = (task.title.clone(), task.updated_at);
            items.push(
                item(key, InboxKind::WorkReview, title, since, built, &seen).with_review(view),
            );
        }
        items.sort_by(|a, b| {
            b.risk
                .score
                .cmp(&a.risk.score)
                .then(a.since.cmp(&b.since))
                .then(a.key.cmp(&b.key))
        });
        Ok(ReviewInbox {
            unseen: items.iter().filter(|i| i.seen == SeenState::Unseen).count(),
            changed_since_seen: items
                .iter()
                .filter(|i| i.seen == SeenState::ChangedSinceSeen)
                .count(),
            items,
        })
    }

    /// Mark an item as looked at, as it is now. Refused when `fingerprint`
    /// is not the item's current one (it changed while it was on screen).
    pub async fn review_inbox_mark_seen(
        &self,
        actor: &Actor,
        key: &str,
        fingerprint: &str,
    ) -> CoreResult<()> {
        let user = seen_user(actor)?;
        self.ensure_current(actor, key, fingerprint).await?;
        self.review_seen()
            .mark(&user, key, fingerprint, aai_core::now())
            .await
    }

    /// Allow a held call once, through the usual approval path, provided it
    /// is still what the owner reviewed.
    pub async fn review_inbox_approve(
        &self,
        actor: &Actor,
        id: ApprovalId,
        fingerprint: &str,
        note: Option<String>,
    ) -> CoreResult<ApprovalOutcome> {
        let key = approval_key(id);
        self.ensure_current(actor, &key, fingerprint).await?;
        let outcome = self.approve_tool_call(actor, id, note).await?;
        self.review_seen().forget(&key).await?;
        Ok(outcome)
    }

    /// Complete reviewed work through the usual review path, provided it is
    /// still what the owner reviewed.
    pub async fn review_inbox_complete(
        &self,
        actor: &Actor,
        task_id: TaskId,
        fingerprint: &str,
        verified: Vec<CriterionVerdict>,
    ) -> CoreResult<Task> {
        let key = task_key(task_id);
        self.ensure_current(actor, &key, fingerprint).await?;
        let done = self.review_complete(actor, task_id, verified).await?;
        self.review_seen().forget(&key).await?;
        Ok(done)
    }

    /// The item's fingerprint now, or an error if it is no longer waiting.
    pub async fn review_inbox_fingerprint(&self, key: &str) -> CoreResult<String> {
        let not_waiting = || CoreError::Conflict(format!("{key} is no longer waiting for review"));
        if let Some(id) = key.strip_prefix("approval:") {
            let id: ApprovalId = id
                .parse()
                .map_err(|_| CoreError::Invalid(format!("not an inbox item: {key}")))?;
            let view = self
                .approvals_pending(None)
                .await?
                .into_iter()
                .find(|v| v.request.id == id)
                .ok_or_else(not_waiting)?;
            Ok(self.build_approval(&view).await?.fingerprint)
        } else if let Some(id) = key.strip_prefix("task:") {
            let id: TaskId = id
                .parse()
                .map_err(|_| CoreError::Invalid(format!("not an inbox item: {key}")))?;
            let view = self.task_view(id).await?;
            if view.detail.task.status != aai_tasks::TaskStatus::Reviewing {
                return Err(not_waiting());
            }
            Ok(self.build_review(&view).await?.fingerprint)
        } else {
            Err(CoreError::Invalid(format!("not an inbox item: {key}")))
        }
    }

    /// Refuse when `actor` may not view the item, before saying anything
    /// about its state, or when it is no longer what they looked at.
    async fn ensure_current(&self, actor: &Actor, key: &str, fingerprint: &str) -> CoreResult<()> {
        if let Some(id) = key.strip_prefix("approval:").and_then(|id| id.parse().ok()) {
            self.require_approval_view(actor, id).await?;
        } else if let Some(id) = key.strip_prefix("task:").and_then(|id| id.parse().ok()) {
            self.require_task_view(actor, id).await?;
        }
        if self.review_inbox_fingerprint(key).await? != fingerprint {
            return Err(CoreError::Conflict(
                "this item changed after you reviewed it; look at it again before deciding".into(),
            ));
        }
        Ok(())
    }

    async fn build_approval(&self, view: &ApprovalView) -> CoreResult<Built> {
        let r = &view.request;
        let mut problems = Vec::new();
        let changes = self.changes_of_runs(&[r.run_id], &mut problems).await?;
        let outside = Outside::default();
        let diff = facts::diff_summary(&changes, &outside);
        // The same classification the grant check uses; a tool that is not in
        // this registry (an MCP or extension tool) is judged by its risk class.
        let action = self
            .tools
            .get(&r.tool)
            .map(|t| GrantAction::for_tool(t.descriptor()));
        let mut paths = facts::argument_paths(&r.arguments);
        paths.extend(diff.files.iter().map(|f| f.path.clone()));
        let facts = ReviewFacts {
            risk_class: Some(r.risk),
            action_deletes: action == Some(GrantAction::Delete),
            action_reaches_outside: matches!(
                action,
                Some(GrantAction::Network | GrantAction::Install | GrantAction::Publish)
            ),
            paths,
            deleted_files: facts::deleted_files(&diff),
            lines_changed: diff.lines_changed,
            unmeasured_files: diff.unmeasured_files,
            tests: TestEvidence::NotApplicable,
            contradicted_claims: 0,
            unconfirmed_calls: 0,
            outside_agent_files: 0,
            files_unknown: false,
        };
        let subject = json!({ "approval": r.id, "tool": r.tool, "args": r.args_digest });
        let fingerprint = facts::fingerprint(subject, &[r.run_id], &changes, &outside);
        Ok(Built {
            diff,
            report: None,
            facts,
            fingerprint,
            problems,
        })
    }

    async fn build_review(&self, view: &TaskView) -> CoreResult<Built> {
        let task = &view.detail.task;
        let mut problems = Vec::new();
        let mut runs: Vec<RunId> = view.runs.iter().map(|r| r.id).collect();
        if runs.len() > MAX_RUNS_PER_TASK {
            problems.push(format!(
                "only the last {MAX_RUNS_PER_TASK} of {} runs are included",
                runs.len()
            ));
            runs.drain(..runs.len() - MAX_RUNS_PER_TASK);
        }
        let mut changes = self.changes_of_runs(&runs, &mut problems).await?;
        let outside = self
            .outside_changes(task.id, &mut changes, &mut problems)
            .await?;
        let diff = facts::diff_summary(&changes, &outside);
        let report = match runs.last() {
            Some(run) => match aai_runreport::build(&self.db, *run).await {
                Ok(r) => Some(facts::report_summary(&r)),
                Err(e) => {
                    tracing::warn!(run = %run, error = %e, "run report could not be built for the review inbox");
                    problems.push(format!("the run report could not be built: {e}"));
                    None
                }
            },
            None => None,
        };
        let mut paths: Vec<String> = diff.files.iter().map(|f| f.path.clone()).collect();
        paths.extend(outside.files.iter().filter_map(|f| f.old_path.clone()));
        let facts = ReviewFacts {
            risk_class: None,
            action_deletes: false,
            action_reaches_outside: false,
            paths,
            deleted_files: facts::deleted_files(&diff),
            lines_changed: diff.lines_changed,
            unmeasured_files: diff.unmeasured_files,
            tests: facts::test_evidence(report.as_ref(), &diff),
            contradicted_claims: report.as_ref().map_or(0, |r| r.contradicted_claims.len()),
            unconfirmed_calls: report.as_ref().map_or(0, |r| r.unconfirmed_calls),
            outside_agent_files: outside.files.len(),
            files_unknown: outside.unknown,
        };
        let result = task.result.as_ref().map(|r| {
            json!({
                "summary": r.summary,
                "evidence": r.evidence.len(),
                "deliverables": r.deliverables.len(),
            })
        });
        let subject = json!({ "task": task.id, "result": result });
        let fingerprint = facts::fingerprint(subject, &runs, &changes, &outside);
        Ok(Built {
            diff,
            report,
            facts,
            fingerprint,
            problems,
        })
    }

    /// The undo record of each run. A run without snapshots changed no file
    /// through the file tools; any other failure is listed as a problem.
    async fn changes_of_runs(
        &self,
        runs: &[RunId],
        problems: &mut Vec<String>,
    ) -> CoreResult<Vec<RunChanges>> {
        let mut out = Vec::new();
        for run in runs {
            match self.undo.changes(*run).await {
                Ok(c) => out.push(c),
                Err(UndoError::NotFound(_)) => {}
                Err(e) => {
                    tracing::warn!(run = %run, error = %e, "file changes could not be read for the review inbox");
                    problems.push(format!(
                        "the file changes of run {run} could not be read: {e}"
                    ));
                }
            }
        }
        Ok(out)
    }
}

fn item(
    key: String,
    kind: InboxKind,
    title: String,
    since: DateTime<Utc>,
    built: Built,
    seen: &HashMap<String, SeenRow>,
) -> InboxItem {
    let mark = seen.get(&key);
    let state = match mark {
        None => SeenState::Unseen,
        Some(row) if row.fingerprint == built.fingerprint => SeenState::Seen,
        Some(_) => SeenState::ChangedSinceSeen,
    };
    InboxItem {
        key,
        kind,
        title,
        since,
        approval: None,
        review: None,
        risk: review_risk::rank(&built.facts),
        diff: built.diff,
        report: built.report,
        fingerprint: built.fingerprint,
        seen: state,
        seen_at: mark.map(|r| r.seen_at),
        problems: built.problems,
    }
}

impl InboxItem {
    fn with_approval(mut self, view: ApprovalView) -> Self {
        self.approval = Some(view);
        self
    }

    fn with_review(mut self, view: TaskView) -> Self {
        self.review = Some(view);
        self
    }
}

pub fn approval_key(id: ApprovalId) -> String {
    format!("approval:{id}")
}

pub fn task_key(id: TaskId) -> String {
    format!("task:{id}")
}

/// "Seen" marks belong to a signed-in person; nobody else has any.
fn seen_user(actor: &Actor) -> CoreResult<String> {
    actor
        .human()
        .map(|h| h.user_id().to_string())
        .ok_or_else(|| {
            CoreError::PermissionDenied("only a signed-in person reviews the inbox".into())
        })
}
