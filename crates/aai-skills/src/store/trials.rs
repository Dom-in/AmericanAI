//! SQL for saved skill tests and their tries (migration `0102_skill_tests.sql`).

use super::*;
use crate::trial::{SkillTest, SkillTestInput, SkillTestRun, TestVerdict};

fn test_from_row(r: &SqliteRow) -> Result<SkillTest> {
    Ok(SkillTest {
        id: r.get("id"),
        skill: SkillRef {
            package_id: r.get("package_id"),
            name: r.get("skill_name"),
        },
        name: r.get("name"),
        input: r.get("input"),
        expects: serde_json::from_str(r.get("expects"))?,
        created_at: parse_ts(r.get("created_at"))?,
        updated_at: parse_ts(r.get("updated_at"))?,
    })
}

fn run_from_row(r: &SqliteRow) -> Result<SkillTestRun> {
    let verdict: Option<String> = r.get("verdict");
    Ok(SkillTestRun {
        id: r.get("id"),
        test_id: r.get("test_id"),
        version: r.get("version"),
        task_id: r.get("task_id"),
        employee_id: r.get("employee_id"),
        expects: serde_json::from_str(r.get("expects"))?,
        verdict: verdict
            .map(|v| TestVerdict::parse(&v).ok_or_else(|| corrupt("test verdict", &v)))
            .transpose()?,
        created_at: parse_ts(r.get("created_at"))?,
    })
}

impl Store {
    pub async fn tests(&self, skill: &SkillRef) -> Result<Vec<SkillTest>> {
        let rows = sqlx::query(
            "SELECT * FROM skill_tests WHERE package_id = ? AND skill_name = ? ORDER BY created_at, id",
        )
        .bind(&skill.package_id)
        .bind(&skill.name)
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(test_from_row).collect()
    }

    pub async fn test(&self, id: &str) -> Result<Option<SkillTest>> {
        let row = sqlx::query("SELECT * FROM skill_tests WHERE id = ?")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?;
        row.as_ref().map(test_from_row).transpose()
    }

    pub async fn insert_test(&self, t: &SkillTest) -> Result<()> {
        sqlx::query(
            "INSERT INTO skill_tests (id, package_id, skill_name, name, input, expects, created_at, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&t.id)
        .bind(&t.skill.package_id)
        .bind(&t.skill.name)
        .bind(&t.name)
        .bind(&t.input)
        .bind(serde_json::to_string(&t.expects)?)
        .bind(ts(t.created_at))
        .bind(ts(t.updated_at))
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn update_test(&self, id: &str, t: &SkillTestInput) -> Result<bool> {
        let r = sqlx::query(
            "UPDATE skill_tests SET name = ?, input = ?, expects = ?, updated_at = ? WHERE id = ?",
        )
        .bind(&t.name)
        .bind(&t.input)
        .bind(serde_json::to_string(&t.expects)?)
        .bind(ts(aai_core::now()))
        .bind(id)
        .execute(&self.pool)
        .await?;
        Ok(r.rows_affected() > 0)
    }

    /// Delete a test and, by cascade, its recorded tries.
    pub async fn delete_test(&self, id: &str) -> Result<bool> {
        let r = sqlx::query("DELETE FROM skill_tests WHERE id = ?")
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(r.rows_affected() > 0)
    }

    pub async fn test_runs(&self, test_id: &str, limit: u32) -> Result<Vec<SkillTestRun>> {
        let rows = sqlx::query(
            "SELECT * FROM skill_test_runs WHERE test_id = ? ORDER BY created_at DESC, id DESC LIMIT ?",
        )
        .bind(test_id)
        .bind(limit)
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(run_from_row).collect()
    }

    pub async fn test_run(&self, id: &str) -> Result<Option<SkillTestRun>> {
        let row = sqlx::query("SELECT * FROM skill_test_runs WHERE id = ?")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?;
        row.as_ref().map(run_from_row).transpose()
    }

    pub async fn insert_test_run(&self, r: &SkillTestRun) -> Result<()> {
        sqlx::query(
            "INSERT INTO skill_test_runs (id, test_id, version, task_id, employee_id, expects, verdict, created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&r.id)
        .bind(&r.test_id)
        .bind(&r.version)
        .bind(&r.task_id)
        .bind(&r.employee_id)
        .bind(serde_json::to_string(&r.expects)?)
        .bind(r.verdict.map(TestVerdict::as_str))
        .bind(ts(r.created_at))
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn set_test_verdict(&self, id: &str, verdict: Option<TestVerdict>) -> Result<bool> {
        let r = sqlx::query("UPDATE skill_test_runs SET verdict = ? WHERE id = ?")
            .bind(verdict.map(TestVerdict::as_str))
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(r.rows_affected() > 0)
    }
}
