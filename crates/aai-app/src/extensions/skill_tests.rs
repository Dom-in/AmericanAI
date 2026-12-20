//! Saved test inputs for a skill, and trying them.
//!
//! The owner keeps a few typical requests per skill and tries them again
//! after an update or a restore. A try is an ordinary task given to an
//! employee who has the skill, so it goes through the same budget gate,
//! pauses, permissions, approvals and emergency stop as any other work, and
//! nothing starts one but a person. The answer is the task's own result; the
//! only automatic judgement is whether it contains the texts the owner
//! expects.

use crate::AppCore;
use aai_core::id::{CompanyId, EmployeeId, TaskId};
use aai_core::{CoreError, CoreResult};
use aai_security::{Action, Actor, AuditEntry, AuditOutcome, Resource};
use aai_skills::{
    ExpectCheck, SkillRef, SkillTest, SkillTestInput, SkillTestRun, TestVerdict, check_expects,
};
use aai_tasks::{NewTask, Task, TaskStatus};
use aai_workforce::SkillPreparer;
use serde::Serialize;
use serde_json::json;

/// Tries shown per test, newest first.
const RUNS_SHOWN: u32 = 10;
/// `TaskSpec::kind` of a try, so it can be told apart from real work.
pub const SKILL_TEST_KIND: &str = "skill_test";

/// A saved test with its latest tries.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SkillTestView {
    pub test: SkillTest,
    pub runs: Vec<SkillTestRunView>,
}

/// One try, with what its task says now.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SkillTestRunView {
    pub run: SkillTestRun,
    /// `None` when the task was deleted.
    pub task_status: Option<TaskStatus>,
    /// What the employee handed in, once there is something.
    pub answer: Option<String>,
    /// Which expected texts the answer contains; empty until there is an answer.
    pub checks: Vec<ExpectCheck>,
}

/// An employee who holds the skill's permission, as a choice for a try.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SkillTester {
    pub employee_id: EmployeeId,
    pub name: String,
    pub company_id: CompanyId,
    pub company_name: String,
}

/// A try that was recorded.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SkillTestStarted {
    pub run: SkillTestRun,
    pub task_id: TaskId,
    /// Why work did not begin (the employee is busy or paused, ...). The
    /// task exists and can be started later.
    pub not_started: Option<String>,
}

impl AppCore {
    /// The saved tests of a skill with their latest tries. Tries whose task
    /// is in a company `actor` may not view are left out.
    pub async fn skill_tests(
        &self,
        actor: &Actor,
        package: &str,
        skill: &str,
    ) -> CoreResult<Vec<SkillTestView>> {
        let mut scope = self.read_scope(actor, Action::TaskView);
        let mut out = Vec::new();
        for test in self.skills.tests(&SkillRef::new(package, skill)).await? {
            let mut runs = Vec::new();
            for run in self.skills.test_runs(&test.id, RUNS_SHOWN).await? {
                let task = self.skill_test_task(&run).await?;
                if scope.shows(task.as_ref().map(|t| t.company)).await? {
                    runs.push(run_view(run, task));
                }
            }
            out.push(SkillTestView { test, runs });
        }
        Ok(out)
    }

    /// The task of a try, or `None` when it was deleted.
    async fn skill_test_task(&self, run: &SkillTestRun) -> CoreResult<Option<Task>> {
        match self.tasks.get_task(task_id(run)?).await {
            Ok(t) => Ok(Some(t)),
            Err(e) => match CoreError::from(e) {
                CoreError::NotFound { .. } => Ok(None),
                other => Err(other),
            },
        }
    }

    /// Employees who hold the skill's permission from both their company and
    /// themselves, in the companies `actor` may view. Starting a try checks
    /// that the skill really reaches them.
    pub async fn skill_testers(
        &self,
        actor: &Actor,
        package: &str,
        skill: &str,
    ) -> CoreResult<Vec<SkillTester>> {
        let qualified = super::skills::skill_permission(package, skill);
        let by_name = format!("skill.{skill}");
        let mut out = Vec::new();
        for company in self.companies_for(actor).await? {
            for e in self.org.list_employees(company.id, false).await? {
                let tools = self.org.effective_tools(e.id).await?;
                if tools.iter().any(|t| *t == qualified || *t == by_name) {
                    out.push(SkillTester {
                        employee_id: e.id,
                        name: e.name,
                        company_id: company.id,
                        company_name: company.name.clone(),
                    });
                }
            }
        }
        Ok(out)
    }

    /// Save a test (`id` = `None`) or change one.
    pub async fn skill_test_save(
        &self,
        actor: &Actor,
        package: &str,
        skill: &str,
        id: Option<&str>,
        input: SkillTestInput,
    ) -> CoreResult<SkillTest> {
        let skill = SkillRef::new(package, skill);
        let resource = Resource::Package {
            name: package.to_string(),
        };
        let detail = json!({ "skill_test": "save", "skill": skill.name, "test": id });
        self.security
            .require_and_record(actor, Action::SettingsChange, &resource, detail.clone())
            .await?;
        let saved = match id {
            Some(id) => self.change_skill_test(&skill, id, input).await,
            None => self
                .skills
                .add_test(&skill, input)
                .await
                .map_err(Into::into),
        };
        self.audit_test_failure(actor, Action::SettingsChange, &resource, detail, &saved)
            .await;
        saved
    }

    async fn change_skill_test(
        &self,
        skill: &SkillRef,
        id: &str,
        input: SkillTestInput,
    ) -> CoreResult<SkillTest> {
        // The audit entry names this skill, so the test must be one of its own.
        if self.skills.test(id).await?.skill != *skill {
            return Err(CoreError::Invalid(
                "the test belongs to another skill".into(),
            ));
        }
        Ok(self.skills.update_test(id, input).await?)
    }

    /// Remove a saved test and the list of its tries. Their tasks stay.
    pub async fn skill_test_delete(&self, actor: &Actor, id: &str) -> CoreResult<()> {
        let test = self.skills.test(id).await?;
        let resource = Resource::Package {
            name: test.skill.package_id.clone(),
        };
        let detail = json!({ "skill_test": "delete", "skill": test.skill.name, "test": id });
        self.security
            .require_and_record(actor, Action::SettingsChange, &resource, detail.clone())
            .await?;
        let done = self.skills.delete_test(id).await.map_err(CoreError::from);
        self.audit_test_failure(actor, Action::SettingsChange, &resource, detail, &done)
            .await;
        done
    }

    /// Try a saved test: create a task with its input for `employee` and
    /// start it. Refused while the emergency stop is engaged and when the
    /// skill would not reach that employee, before anything is created.
    pub async fn skill_test_start(
        &self,
        actor: &Actor,
        test_id: &str,
        employee: EmployeeId,
    ) -> CoreResult<SkillTestStarted> {
        let test = self.skills.test(test_id).await?;
        let who = self.org.get_employee(employee).await?;
        let resource = Resource::Task {
            company: who.company_id,
            task: None,
        };
        let detail = json!({
            "skill_test": "start", "test": test.id, "skill": test.skill.qualified(),
            "employee": employee,
        });
        self.security
            .require_and_record(actor, Action::TaskCreate, &resource, detail.clone())
            .await?;
        let started = self.start_skill_test(&test, who).await;
        self.audit_test_failure(actor, Action::TaskCreate, &resource, detail, &started)
            .await;
        started
    }

    async fn start_skill_test(
        &self,
        test: &SkillTest,
        who: aai_org::Employee,
    ) -> CoreResult<SkillTestStarted> {
        self.ensure_running()?;
        let version = self.skill_version_reaching(test, &who).await?;
        let tasks = self.owner_tasks();
        let mut new = NewTask::new(who.company_id, format!("Skill test: {}", test.name));
        new.description = test.input.clone();
        new.status = Some(TaskStatus::Ready);
        new.spec.kind = Some(SKILL_TEST_KIND.into());
        let task = tasks.create_task(new).await?;
        let run = self
            .skills
            .record_test_run(test, &version, &task.id.to_string(), &who.id.to_string())
            .await?;
        tasks.assign(task.id, who.id).await?;
        let not_started = self
            .start_task_work(task.id)
            .await
            .err()
            .map(|e| e.to_string());
        Ok(SkillTestStarted {
            run,
            task_id: task.id,
            not_started,
        })
    }

    /// The version of the skill that would go into a run of `who` now, or
    /// why none would.
    async fn skill_version_reaching(
        &self,
        test: &SkillTest,
        who: &aai_org::Employee,
    ) -> CoreResult<String> {
        let ctx = SkillPreparer::new(
            self.skills.clone(),
            self.org.clone(),
            self.engine.store().clone(),
        )
        .with_registry(self.tools.clone())
        .context_for(who.id)
        .await?;
        if let Some(s) = ctx.included.iter().find(|s| s.skill == test.skill) {
            return Ok(s.version.clone());
        }
        let why = if ctx.omitted.contains(&test.skill) {
            "it does not fit next to the employee's other skills".to_string()
        } else {
            let grants = [
                test.skill.qualified(),
                format!("skill.{}", test.skill.qualified()),
                format!("skill.{}", test.skill.name),
            ];
            ctx.refused
                .into_iter()
                .find(|r| grants.contains(&r.subject))
                .map(|r| r.reason)
                .unwrap_or_else(|| "the employee has not been given it".to_string())
        };
        Err(CoreError::Conflict(format!(
            "{} does not get the skill \"{}\": {why}",
            who.name, test.skill.name
        )))
    }

    /// Record (or clear) what the person thinks of a try's answer.
    pub async fn skill_test_judge(
        &self,
        actor: &Actor,
        run_id: &str,
        verdict: Option<TestVerdict>,
    ) -> CoreResult<SkillTestRunView> {
        let run = self.skills.test_run(run_id).await?;
        self.require_task_view(actor, task_id(&run)?).await?;
        let test = self.skills.test(&run.test_id).await?;
        let resource = Resource::Package {
            name: test.skill.package_id.clone(),
        };
        let detail = json!({ "skill_test": "judge", "run": run_id, "verdict": verdict });
        self.security
            .require_and_record(actor, Action::SettingsChange, &resource, detail.clone())
            .await?;
        let judged = self.judge_skill_test(run, verdict).await;
        self.audit_test_failure(actor, Action::SettingsChange, &resource, detail, &judged)
            .await;
        judged
    }

    async fn judge_skill_test(
        &self,
        run: SkillTestRun,
        verdict: Option<TestVerdict>,
    ) -> CoreResult<SkillTestRunView> {
        let task = self.skill_test_task(&run).await?;
        if verdict.is_some() && answer_of(task.as_ref()).is_none() {
            return Err(CoreError::Conflict(
                "there is no answer to judge yet".into(),
            ));
        }
        Ok(run_view(
            self.skills.judge_test_run(&run.id, verdict).await?,
            task,
        ))
    }

    async fn audit_test_failure<T>(
        &self,
        actor: &Actor,
        action: Action,
        resource: &Resource,
        detail: serde_json::Value,
        outcome: &CoreResult<T>,
    ) {
        let Err(e) = outcome else { return };
        let entry = AuditEntry::new(actor, action, resource, AuditOutcome::Failed)
            .with_reason(e.to_string())
            .with_details(detail);
        if let Err(audit) = self.security.audit().record(entry).await {
            tracing::error!(error = %audit, "could not record that a skill test change was not applied");
        }
    }
}

/// What the employee handed in, once there is something.
fn answer_of(task: Option<&Task>) -> Option<String> {
    let summary = task?.result.as_ref()?.summary.trim();
    (!summary.is_empty()).then(|| summary.to_string())
}

fn run_view(run: SkillTestRun, task: Option<Task>) -> SkillTestRunView {
    let answer = answer_of(task.as_ref());
    SkillTestRunView {
        checks: answer
            .as_deref()
            .map(|a| check_expects(&run.expects, a))
            .unwrap_or_default(),
        task_status: task.map(|t| t.status),
        answer,
        run,
    }
}

fn task_id(run: &SkillTestRun) -> CoreResult<TaskId> {
    run.task_id
        .parse()
        .map_err(|_| CoreError::Internal(format!("skill test run {} has no valid task", run.id)))
}
