//! Saved test inputs: keeping them, and recording the tries. Nothing here
//! starts work; the application creates the task and records it here.

use super::SkillService;
use crate::error::{SkillError, SkillResult};
use crate::model::SkillRef;
use crate::trial::{
    SkillTest, SkillTestInput, SkillTestRun, TEST_EXPECT_MAX_CHARS, TEST_EXPECTS_MAX,
    TEST_INPUT_MAX_CHARS, TEST_NAME_MAX_CHARS, TESTS_PER_SKILL, TestVerdict,
};
use uuid::Uuid;

fn text(what: &str, value: &str, max: usize) -> SkillResult<String> {
    let value = value.trim();
    if value.is_empty() {
        return Err(SkillError::Invalid(format!("{what} is empty")));
    }
    if value.chars().count() > max {
        return Err(SkillError::Invalid(format!(
            "{what} is longer than {max} characters"
        )));
    }
    Ok(value.to_string())
}

fn cleaned(input: SkillTestInput) -> SkillResult<SkillTestInput> {
    let mut expects: Vec<String> = Vec::new();
    for e in input.expects.iter().filter(|e| !e.trim().is_empty()) {
        let e = text("an expected text", e, TEST_EXPECT_MAX_CHARS)?;
        if !expects.contains(&e) {
            expects.push(e);
        }
    }
    if expects.len() > TEST_EXPECTS_MAX {
        return Err(SkillError::Invalid(format!(
            "a test can expect at most {TEST_EXPECTS_MAX} texts"
        )));
    }
    Ok(SkillTestInput {
        name: text("the test's name", &input.name, TEST_NAME_MAX_CHARS)?,
        input: text("the test's request", &input.input, TEST_INPUT_MAX_CHARS)?,
        expects,
    })
}

impl SkillService {
    /// The saved tests of a skill, oldest first.
    pub async fn tests(&self, skill: &SkillRef) -> SkillResult<Vec<SkillTest>> {
        Ok(self.store.tests(skill).await?)
    }

    pub async fn test(&self, id: &str) -> SkillResult<SkillTest> {
        self.store
            .test(id)
            .await?
            .ok_or_else(|| SkillError::not_found("skill test", id))
    }

    /// Save a new test for a skill of an installed package.
    pub async fn add_test(
        &self,
        skill: &SkillRef,
        input: SkillTestInput,
    ) -> SkillResult<SkillTest> {
        self.require_installed_skill(skill).await?;
        let input = cleaned(input)?;
        if self.store.tests(skill).await?.len() >= TESTS_PER_SKILL {
            return Err(SkillError::Invalid(format!(
                "a skill can have at most {TESTS_PER_SKILL} saved tests"
            )));
        }
        let now = aai_core::now();
        let test = SkillTest {
            id: Uuid::now_v7().to_string(),
            skill: skill.clone(),
            name: input.name,
            input: input.input,
            expects: input.expects,
            created_at: now,
            updated_at: now,
        };
        self.store.insert_test(&test).await?;
        // As stored: the database keeps times less finely than the clock.
        self.test(&test.id).await
    }

    /// Change a saved test. Earlier tries keep the expectations they had.
    pub async fn update_test(&self, id: &str, input: SkillTestInput) -> SkillResult<SkillTest> {
        let input = cleaned(input)?;
        if !self.store.update_test(id, &input).await? {
            return Err(SkillError::not_found("skill test", id));
        }
        self.test(id).await
    }

    /// Remove a test and its recorded tries. The tasks they ran as stay.
    pub async fn delete_test(&self, id: &str) -> SkillResult<()> {
        if !self.store.delete_test(id).await? {
            return Err(SkillError::not_found("skill test", id));
        }
        Ok(())
    }

    /// The tries of a test, newest first.
    pub async fn test_runs(&self, test_id: &str, limit: u32) -> SkillResult<Vec<SkillTestRun>> {
        Ok(self.store.test_runs(test_id, limit).await?)
    }

    pub async fn test_run(&self, id: &str) -> SkillResult<SkillTestRun> {
        self.store
            .test_run(id)
            .await?
            .ok_or_else(|| SkillError::not_found("skill test run", id))
    }

    /// Record that `test` is being tried as `task_id`.
    pub async fn record_test_run(
        &self,
        test: &SkillTest,
        version: &str,
        task_id: &str,
        employee_id: &str,
    ) -> SkillResult<SkillTestRun> {
        let run = SkillTestRun {
            id: Uuid::now_v7().to_string(),
            test_id: test.id.clone(),
            version: version.to_string(),
            task_id: task_id.to_string(),
            employee_id: employee_id.to_string(),
            expects: test.expects.clone(),
            verdict: None,
            created_at: aai_core::now(),
        };
        self.store.insert_test_run(&run).await?;
        self.test_run(&run.id).await
    }

    /// Record (or clear) a person's verdict on a try.
    pub async fn judge_test_run(
        &self,
        id: &str,
        verdict: Option<TestVerdict>,
    ) -> SkillResult<SkillTestRun> {
        if !self.store.set_test_verdict(id, verdict).await? {
            return Err(SkillError::not_found("skill test run", id));
        }
        self.test_run(id).await
    }
}
