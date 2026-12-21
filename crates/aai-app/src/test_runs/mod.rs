//! The Testing page: every test run the app recorded, newest first.
//!
//! Two sources, one list. An **employee's** test command (`cargo.test`, or
//! `shell.run` with a test tool) is recorded by [`watch`] around the process
//! the app starts; a **person's** run of an approved test action comes from
//! [`crate::repo_actions`]. Either way the result is the exit code of a real
//! process: no tool, command or screen takes a result.
//!
//! A run belongs to its task and says which commit it ran on. Whether the
//! code is still the same is worked out from the files when asked
//! ([`AppCore::test_runs_code`]), never stored. A person can use a passed run
//! as proof for an acceptance criterion ([`AppCore::test_run_use_as_proof`]);
//! runs never verify anything by themselves, because the employee may have
//! changed the tests too.
//!
//! Not recorded: tests run inside vendor apps (Claude Code and others), which
//! start their own processes and give this app no exit code.

mod live;
mod views;
pub mod watch;

pub use live::LiveTests;
pub use views::*;

use crate::AppCore;
use crate::repo_actions::clone_of;
use crate::repo_actions::proof::RunProof;
use crate::repo_actions::run::read_code;
use aai_core::id::CompanyId;
use aai_core::{CoreError, CoreResult};
use aai_projectkit::ProjectKitError;
use aai_projectkit::testruns::{TestRunEnd, TestRunFilter, TestRunRow, TestRunStore};
use aai_security::{Action, Actor, Decision, Resource};
use aai_tasks::EvidenceKind;
use serde_json::json;
use std::collections::HashMap;
use std::path::Path;
use uuid::Uuid;

/// Runs per page, and the most a caller may ask for.
pub const PAGE_RUNS: u32 = 50;
pub const MAX_PAGE_RUNS: u32 = 100;
/// Evidence made from an employee's run points back to it with this prefix.
const PROOF_PREFIX: &str = "test-run:";

impl AppCore {
    fn test_run_store(&self) -> TestRunStore {
        TestRunStore::new(&self.db)
    }

    async fn may_see_tests(&self, actor: &Actor, company: Option<CompanyId>) -> CoreResult<()> {
        let (action, resource) = match company {
            Some(c) => (Action::RunView, Resource::Company(c)),
            None => (Action::CompanyView, Resource::App),
        };
        self.security.require(actor, action, &resource).await?;
        Ok(())
    }

    /// The company's repositories, and those that belong to no company when
    /// the person may see the whole installation.
    async fn repositories_for_tests(
        &self,
        actor: &Actor,
        company: CompanyId,
    ) -> CoreResult<Vec<TestRepository>> {
        let all = self
            .security
            .authorize(actor, Action::CompanyView, &Resource::App)
            .await?
            == Decision::Allow;
        let mut out = Vec::new();
        for repo in self.git.list_repositories().await? {
            let theirs = match self.repo_company(&repo).await? {
                Some(c) => c == company,
                None => all,
            };
            if theirs {
                out.push(TestRepository {
                    id: repo.id,
                    name: repo.full_name(),
                    project_id: repo.project_id,
                });
            }
        }
        Ok(out)
    }

    /// Where the owner can start tests for this company.
    pub async fn test_run_repositories(
        &self,
        actor: &Actor,
        company: CompanyId,
    ) -> CoreResult<Vec<TestRepository>> {
        self.may_see_tests(actor, Some(company)).await?;
        self.repositories_for_tests(actor, company).await
    }

    /// Runs still recorded as running that this app does not run.
    async fn settle_interrupted_tests(&self) -> CoreResult<()> {
        self.settle_interrupted_actions().await?;
        let store = self.test_run_store();
        for id in store.running().await? {
            if self.live_tests.holds(id) {
                continue;
            }
            let end = TestRunEnd {
                status: TestStatus::Interrupted,
                exit_code: None,
                output: String::new(),
                output_cut: false,
                error: None,
                counts: None,
                code_digest: None,
            };
            match store.finish(id, &end, aai_core::now()).await {
                // Conflict: it ended by itself between the two looks.
                Ok(()) | Err(ProjectKitError::Conflict(_)) => {}
                Err(e) => return Err(e.into()),
            }
        }
        Ok(())
    }

    /// One page of a company's test runs.
    pub async fn test_runs(&self, actor: &Actor, q: TestRunQuery) -> CoreResult<TestRunPage> {
        self.may_see_tests(actor, Some(q.company)).await?;
        self.settle_interrupted_tests().await?;
        let limit = q.limit.unwrap_or(PAGE_RUNS).clamp(1, MAX_PAGE_RUNS);
        let repositories = self
            .repositories_for_tests(actor, q.company)
            .await?
            .into_iter()
            .map(|r| r.id)
            .collect();
        let rows = self
            .test_run_store()
            .list(&TestRunFilter {
                company: Some(q.company),
                repositories,
                project: q.project,
                task: q.task,
                result: q.result,
                before: q.before,
                limit: limit + 1,
            })
            .await?;
        let more = rows.len() > limit as usize;
        let runs: Vec<TestRunView> = rows.iter().take(limit as usize).map(Into::into).collect();
        Ok(TestRunPage {
            next: runs.last().filter(|_| more).map(|r| r.id),
            runs,
        })
    }

    /// A run this person may see; one of a company they may not see is
    /// refused before anything about it is told.
    async fn test_run_visible(&self, actor: &Actor, id: Uuid) -> CoreResult<TestRunRow> {
        let row = self.test_run_store().get(id).await?;
        let company = match (row.company, row.repository) {
            (Some(c), _) => Some(c),
            (None, Some(r)) => {
                self.repo_company(&self.git.get_repository(r).await?)
                    .await?
            }
            (None, None) => None,
        };
        self.may_see_tests(actor, company).await?;
        Ok(row)
    }

    /// One run with its output (so far, for an action still running).
    pub async fn test_run(&self, actor: &Actor, id: Uuid) -> CoreResult<TestRunDetail> {
        self.test_run_visible(actor, id).await?;
        self.settle_interrupted_tests().await?;
        let mut row = self.test_run_store().get(id).await?;
        if row.source == TestRunSource::Action && row.status == TestStatus::Running {
            let live = self.repo_action_run_get(actor, id).await?;
            (row.output, row.output_cut) = (live.output, live.output_cut);
        }
        let criteria = match row.task {
            Some(t) if row.status == TestStatus::Passed && row.own_folder => {
                self.tasks.get_task(t).await?.spec.acceptance_criteria
            }
            _ => Vec::new(),
        };
        Ok(TestRunDetail {
            run: (&row).into(),
            output: row.output,
            output_cut: row.output_cut,
            error: row.error,
            criteria,
        })
    }

    /// For each run, whether its code is still what it tested. Reads the
    /// files of each work folder once.
    pub async fn test_runs_code(
        &self,
        actor: &Actor,
        ids: &[Uuid],
    ) -> CoreResult<Vec<TestRunCode>> {
        if ids.len() > MAX_PAGE_RUNS as usize {
            return Err(CoreError::Invalid(format!(
                "ask about at most {MAX_PAGE_RUNS} runs at a time"
            )));
        }
        let mut folders = HashMap::new();
        let mut out = Vec::with_capacity(ids.len());
        for &id in ids {
            let row = self.test_run_visible(actor, id).await?;
            let code = self.tested_code(&row, &mut folders).await?;
            out.push(TestRunCode { id, code });
        }
        Ok(out)
    }

    /// `folders` keeps the code read so far, by folder.
    async fn tested_code(
        &self,
        row: &TestRunRow,
        folders: &mut HashMap<String, Option<String>>,
    ) -> CoreResult<TestedCode> {
        let (Some(tested), Some(repository)) = (&row.code_digest, row.repository) else {
            return Ok(TestedCode::Unknown);
        };
        if row.status == TestStatus::Running {
            return Ok(TestedCode::Unknown);
        }
        if !Path::new(&row.folder).is_dir() {
            return Ok(TestedCode::FolderGone);
        }
        let now = match folders.get(&row.folder) {
            Some(known) => known.clone(),
            None => {
                let repo = self.git.get_repository(repository).await?;
                let digest = match clone_of(&repo) {
                    Ok(clone) => read_code(&clone, Path::new(&row.folder))
                        .await
                        .map(|c| c.digest),
                    Err(e) => {
                        tracing::warn!(repository = %repository, error = %e, "tested code could not be compared");
                        None
                    }
                };
                folders.insert(row.folder.clone(), digest.clone());
                digest
            }
        };
        Ok(match now {
            Some(d) if d == *tested => TestedCode::Current,
            Some(_) => TestedCode::Changed,
            None => TestedCode::Unknown,
        })
    }

    /// Record a passed run as evidence for criterion number `criterion` (from
    /// 0) of its task. A person decides that it proves the criterion; the
    /// facts come from the run. Refused unless the run passed in the task's
    /// own folder and the code there is still what it tested.
    pub async fn test_run_use_as_proof(
        &self,
        actor: &Actor,
        id: Uuid,
        criterion: u32,
    ) -> CoreResult<TestRunView> {
        if actor.human().is_none() {
            return Err(CoreError::PermissionDenied(
                "only a signed-in person decides what a run proves".into(),
            ));
        }
        let row = self.test_run_visible(actor, id).await?;
        let no = |why: &str| Err(CoreError::Invalid(why.to_string()));
        if row.status != TestStatus::Passed {
            return no("only tests that passed can be proof");
        }
        let store = self.test_run_store();
        if row.source == TestRunSource::Action {
            self.repo_action_use_as_proof(actor, id, criterion).await?;
            return Ok((&store.get(id).await?).into());
        }
        let (Some(task_id), true) = (row.task, row.own_folder) else {
            return no(
                "these tests did not run in the task's own folder, so they say nothing about it",
            );
        };
        let task = self.tasks.get_task(task_id).await?;
        let index = criterion as usize;
        if index >= task.spec.acceptance_criteria.len() {
            return Err(CoreError::Invalid(format!(
                "the task has no acceptance criterion #{}",
                index + 1
            )));
        }
        match self.tested_code(&row, &mut HashMap::new()).await? {
            TestedCode::Current => {}
            TestedCode::Changed => {
                return Err(CoreError::Conflict(
                    "the code changed after these tests; run them again and use the new result"
                        .into(),
                ));
            }
            TestedCode::FolderGone => return no("the task's work folder is gone"),
            TestedCode::Unknown => {
                return no("it is unclear which code these tests ran on; run them again");
            }
        }
        self.record_run_proof(
            actor,
            &task,
            RunProof {
                criterion: index,
                kind: EvidenceKind::Test,
                description: describe(&row),
                reference: format!("{PROOF_PREFIX}{id}"),
                details: json!({
                    "test_run": "use_as_proof",
                    "run": id.to_string(),
                    "criterion": index,
                    "command": row.command,
                }),
            },
        )
        .await?;
        store.mark_proof(id, criterion, aai_core::now()).await?;
        Ok((&store.get(id).await?).into())
    }
}

/// Facts of the run only.
fn describe(run: &TestRunRow) -> String {
    let counts = run
        .counts
        .map(|c| {
            format!(
                ", {} passed, {} failed, {} skipped",
                c.passed, c.failed, c.skipped
            )
        })
        .unwrap_or_default();
    let commit: String = run.commit.iter().flat_map(|c| c.chars().take(10)).collect();
    let changes = if run.uncommitted {
        " with uncommitted changes"
    } else {
        ""
    };
    format!(
        "Tests run by {} ended with exit code 0{counts}, on commit {commit}{changes}. Command: {}",
        run.employee_name.as_deref().unwrap_or("an employee"),
        run.command.lines().next().unwrap_or_default()
    )
}
