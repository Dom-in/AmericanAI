//! Persistence of scenarios, runs, evidence references and bug reports.
//!
//! Runs are insert-only: once recorded, a run (and in particular its
//! [`TestKind`]) is never updated. SQL built with `format!` is assembled only
//! from the column-list constants in this file.

use crate::bug::{BugReport, BugStatus, Retest, retest_outcome};
use crate::error::{Result, WinTestError};
use crate::evidence::{
    EvidenceFile, Measurement, StepResult, TestKind, TestRun, TestRunData, enum_parse, enum_str,
};
use crate::scenario::{BugId, ScenarioId, TestRunId, TestScenario};
use aai_core::id::TaskId;
use aai_storage::{Db, StorageError, parse_ts, ts};
use sqlx::sqlite::SqliteRow;
use sqlx::{Row, SqlitePool};
use std::str::FromStr;

const RUN_COLS: &str = "id, kind, status, scenario_id, scenario_name, task_id, employee_id, project_id, environment, \
                        exit_info, summary, started_at, finished_at";
const STEP_COLS: &str =
    "run_id, step_index, name, action, expected, actual, outcome, duration_ms, error, evidence";
const MEASUREMENT_COLS: &str = "run_id, seq, step_index, name, value, unit, detail";
const EVIDENCE_COLS: &str =
    "id, run_id, seq, step_index, kind, label, path, sha256, size_bytes, created_at";
const BUG_COLS: &str = "id, run_id, found_by, title, severity, status, steps_to_reproduce, expected, actual, evidence, \
                        created_at, updated_at";

fn corrupt(what: &str, value: &str) -> WinTestError {
    WinTestError::Storage(StorageError::Corrupt(format!("{what} {value:?}")))
}

fn parse_id<T: FromStr>(what: &str, s: &str) -> Result<T> {
    s.parse().map_err(|_| corrupt(what, s))
}

fn parse_opt_id<T: FromStr>(what: &str, s: Option<String>) -> Result<Option<T>> {
    s.map(|s| parse_id(what, &s)).transpose()
}

fn to_index(what: &str, v: i64) -> Result<usize> {
    usize::try_from(v).map_err(|_| corrupt(what, &v.to_string()))
}

/// Filter for [`EvidenceStore::list_runs`]. Unset fields match everything.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RunFilter {
    pub task_id: Option<TaskId>,
    pub scenario_id: Option<ScenarioId>,
    pub kind: Option<TestKind>,
    /// Maximum number of runs (newest first). `None` = 100.
    pub limit: Option<u32>,
}

#[derive(Clone)]
pub struct EvidenceStore {
    pool: SqlitePool,
}

impl EvidenceStore {
    pub fn new(db: &Db) -> Self {
        Self {
            pool: db.pool().clone(),
        }
    }

    // ---------------------------------------------------------- scenarios

    /// Insert or replace a scenario definition.
    pub async fn save_scenario(&self, scenario: &TestScenario) -> Result<()> {
        scenario.validate()?;
        let now = ts(aai_core::now());
        sqlx::query(
            "INSERT INTO test_scenarios (id, name, description, project_id, definition, created_at, updated_at)
             VALUES (?,?,?,?,?,?,?)
             ON CONFLICT(id) DO UPDATE SET name=excluded.name, description=excluded.description,
                 project_id=excluded.project_id, definition=excluded.definition, updated_at=excluded.updated_at",
        )
        .bind(scenario.id.to_string())
        .bind(&scenario.name)
        .bind(&scenario.description)
        .bind(scenario.project_id.map(|p| p.to_string()))
        .bind(serde_json::to_string(scenario)?)
        .bind(&now)
        .bind(&now)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn get_scenario(&self, id: ScenarioId) -> Result<Option<TestScenario>> {
        let row = sqlx::query("SELECT definition FROM test_scenarios WHERE id=?")
            .bind(id.to_string())
            .fetch_optional(&self.pool)
            .await?;
        row.map(|r| Ok(serde_json::from_str(r.get("definition"))?))
            .transpose()
    }

    pub async fn list_scenarios(&self) -> Result<Vec<TestScenario>> {
        let rows = sqlx::query("SELECT definition FROM test_scenarios ORDER BY name, id")
            .fetch_all(&self.pool)
            .await?;
        rows.iter()
            .map(|r| Ok(serde_json::from_str(r.get("definition"))?))
            .collect()
    }

    // --------------------------------------------------------------- runs

    /// Record a run with its step results, measurements and evidence
    /// references, atomically. A run can be saved only once.
    pub async fn save_run(&self, run: &TestRun) -> Result<()> {
        let mut tx = aai_storage::begin_write(&self.pool).await?;
        let inserted = sqlx::query(sqlx::AssertSqlSafe(format!(
            "INSERT INTO test_runs ({RUN_COLS}) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?) ON CONFLICT(id) DO NOTHING"
        )))
        .bind(run.id.to_string())
        .bind(run.kind().as_str())
        .bind(enum_str(&run.status)?)
        .bind(run.scenario_id.map(|s| s.to_string()))
        .bind(&run.scenario_name)
        .bind(run.task_id.map(|t| t.to_string()))
        .bind(run.tester.map(|e| e.to_string()))
        .bind(run.project_id.map(|p| p.to_string()))
        .bind(serde_json::to_string(&run.environment)?)
        .bind(run.exit.as_ref().map(serde_json::to_string).transpose()?)
        .bind(&run.summary)
        .bind(ts(run.started_at))
        .bind(ts(run.finished_at))
        .execute(&mut *tx)
        .await?;
        if inserted.rows_affected() == 0 {
            return Err(WinTestError::Invalid(format!(
                "test run {} is already recorded; runs are never overwritten",
                run.id
            )));
        }
        for step in &run.steps {
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "INSERT INTO test_step_results ({STEP_COLS}) VALUES (?,?,?,?,?,?,?,?,?,?)"
            )))
            .bind(run.id.to_string())
            .bind(step.index as i64)
            .bind(&step.name)
            .bind(serde_json::to_string(&step.action)?)
            .bind(&step.expected)
            .bind(&step.actual)
            .bind(enum_str(&step.outcome)?)
            .bind(step.duration_ms as i64)
            .bind(&step.error)
            .bind(serde_json::to_string(&step.evidence)?)
            .execute(&mut *tx)
            .await?;
        }
        for (seq, m) in run.measurements.iter().enumerate() {
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "INSERT INTO test_measurements ({MEASUREMENT_COLS}) VALUES (?,?,?,?,?,?,?)"
            )))
            .bind(run.id.to_string())
            .bind(seq as i64)
            .bind(m.step_index.map(|i| i as i64))
            .bind(&m.name)
            .bind(m.value)
            .bind(&m.unit)
            .bind(&m.detail)
            .execute(&mut *tx)
            .await?;
        }
        for (seq, e) in run.evidence.iter().enumerate() {
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "INSERT INTO test_evidence ({EVIDENCE_COLS}) VALUES (?,?,?,?,?,?,?,?,?,?)"
            )))
            .bind(e.id.to_string())
            .bind(run.id.to_string())
            .bind(seq as i64)
            .bind(e.step_index.map(|i| i as i64))
            .bind(enum_str(&e.kind)?)
            .bind(&e.label)
            .bind(e.path.to_string_lossy().into_owned())
            .bind(&e.sha256)
            .bind(e.size_bytes as i64)
            .bind(ts(e.created_at))
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    pub async fn get_run(&self, id: TestRunId) -> Result<Option<TestRun>> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {RUN_COLS} FROM test_runs WHERE id=?"
        )))
        .bind(id.to_string())
        .fetch_optional(&self.pool)
        .await?;
        match row {
            Some(row) => Ok(Some(self.load_run(&row).await?)),
            None => Ok(None),
        }
    }

    /// Runs matching the filter, newest first.
    pub async fn list_runs(&self, filter: &RunFilter) -> Result<Vec<TestRun>> {
        // Fixed statement: every filter is a bound parameter that is either
        // NULL (no constraint) or the value to match.
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {RUN_COLS} FROM test_runs
             WHERE (?1 IS NULL OR task_id = ?1) AND (?2 IS NULL OR scenario_id = ?2) AND (?3 IS NULL OR kind = ?3)
             ORDER BY started_at DESC, id DESC LIMIT ?4"
        )))
        .bind(filter.task_id.map(|t| t.to_string()))
        .bind(filter.scenario_id.map(|s| s.to_string()))
        .bind(filter.kind.map(|k| k.as_str()))
        .bind(i64::from(filter.limit.unwrap_or(100)))
        .fetch_all(&self.pool)
        .await?;
        let mut runs = Vec::with_capacity(rows.len());
        for row in &rows {
            runs.push(self.load_run(row).await?);
        }
        Ok(runs)
    }

    async fn load_run(&self, row: &SqliteRow) -> Result<TestRun> {
        let id_text: String = row.get("id");
        let id: TestRunId = parse_id("test run id", &id_text)?;
        let kind_text: String = row.get("kind");
        let kind = TestKind::parse(&kind_text).ok_or_else(|| corrupt("test kind", &kind_text))?;

        let step_rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {STEP_COLS} FROM test_step_results WHERE run_id=? ORDER BY step_index"
        )))
        .bind(&id_text)
        .fetch_all(&self.pool)
        .await?;
        let steps = step_rows
            .iter()
            .map(|r| {
                Ok(StepResult {
                    index: to_index("step index", r.get("step_index"))?,
                    name: r.get("name"),
                    action: serde_json::from_str(r.get("action"))?,
                    expected: r.get("expected"),
                    actual: r.get("actual"),
                    outcome: enum_parse(r.get("outcome"))?,
                    duration_ms: r.get::<i64, _>("duration_ms").max(0) as u64,
                    error: r.get("error"),
                    evidence: serde_json::from_str(r.get("evidence"))?,
                })
            })
            .collect::<Result<Vec<_>>>()?;

        let measurement_rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {MEASUREMENT_COLS} FROM test_measurements WHERE run_id=? ORDER BY seq"
        )))
        .bind(&id_text)
        .fetch_all(&self.pool)
        .await?;
        let measurements = measurement_rows
            .iter()
            .map(|r| {
                Ok(Measurement {
                    step_index: r
                        .get::<Option<i64>, _>("step_index")
                        .map(|i| to_index("step index", i))
                        .transpose()?,
                    name: r.get("name"),
                    value: r.get("value"),
                    unit: r.get("unit"),
                    detail: r.get("detail"),
                })
            })
            .collect::<Result<Vec<_>>>()?;

        let evidence_rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {EVIDENCE_COLS} FROM test_evidence WHERE run_id=? ORDER BY seq"
        )))
        .bind(&id_text)
        .fetch_all(&self.pool)
        .await?;
        let evidence = evidence_rows
            .iter()
            .map(|r| {
                Ok(EvidenceFile {
                    id: parse_id("evidence id", r.get("id"))?,
                    kind: enum_parse(r.get("kind"))?,
                    label: r.get("label"),
                    path: r.get::<String, _>("path").into(),
                    sha256: r.get("sha256"),
                    size_bytes: r.get::<i64, _>("size_bytes").max(0) as u64,
                    step_index: r
                        .get::<Option<i64>, _>("step_index")
                        .map(|i| to_index("step index", i))
                        .transpose()?,
                    created_at: parse_ts(r.get("created_at"))?,
                })
            })
            .collect::<Result<Vec<_>>>()?;

        let data = TestRunData {
            id,
            scenario_id: parse_opt_id("scenario id", row.get("scenario_id"))?,
            scenario_name: row.get("scenario_name"),
            task_id: parse_opt_id("task id", row.get("task_id"))?,
            tester: parse_opt_id("employee id", row.get("employee_id"))?,
            project_id: parse_opt_id("project id", row.get("project_id"))?,
            environment: serde_json::from_str(row.get("environment"))?,
            started_at: parse_ts(row.get("started_at"))?,
            finished_at: parse_ts(row.get("finished_at"))?,
            status: enum_parse(row.get("status"))?,
            summary: row.get("summary"),
            steps,
            measurements,
            evidence,
            exit: row
                .get::<Option<String>, _>("exit_info")
                .map(|s| serde_json::from_str(&s))
                .transpose()?,
        };
        Ok(TestRun::restored(kind, data))
    }

    // --------------------------------------------------------------- bugs

    /// Record a bug report. The run it refers to must already be saved.
    pub async fn file_bug(&self, bug: &BugReport) -> Result<()> {
        if self.get_run(bug.run_id).await?.is_none() {
            return Err(WinTestError::Invalid(format!(
                "bug {} refers to run {}, which is not recorded",
                bug.id, bug.run_id
            )));
        }
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "INSERT INTO bug_reports ({BUG_COLS}) VALUES (?,?,?,?,?,?,?,?,?,?,?,?)"
        )))
        .bind(bug.id.to_string())
        .bind(bug.run_id.to_string())
        .bind(bug.found_by.as_str())
        .bind(&bug.title)
        .bind(enum_str(&bug.severity)?)
        .bind(enum_str(&bug.status)?)
        .bind(serde_json::to_string(&bug.steps_to_reproduce)?)
        .bind(&bug.expected)
        .bind(&bug.actual)
        .bind(serde_json::to_string(&bug.evidence)?)
        .bind(ts(bug.created_at))
        .bind(ts(bug.updated_at))
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn get_bug(&self, id: BugId) -> Result<Option<BugReport>> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {BUG_COLS} FROM bug_reports WHERE id=?"
        )))
        .bind(id.to_string())
        .fetch_optional(&self.pool)
        .await?;
        row.map(|r| bug_from_row(&r)).transpose()
    }

    /// Bug reports, newest first, optionally only those in one status.
    pub async fn list_bugs(&self, status: Option<BugStatus>) -> Result<Vec<BugReport>> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {BUG_COLS} FROM bug_reports WHERE (?1 IS NULL OR status = ?1) ORDER BY created_at DESC, id DESC"
        )))
        .bind(status.map(|s| enum_str(&s)).transpose()?)
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(bug_from_row).collect()
    }

    /// Set a bug's status by hand (for example to close it as "won't fix").
    /// `Verified` and `Reopened` are evidence-backed states and can only be
    /// reached through [`EvidenceStore::record_retest`].
    pub async fn set_bug_status(&self, id: BugId, status: BugStatus) -> Result<BugReport> {
        if matches!(status, BugStatus::Verified | BugStatus::Reopened) {
            return Err(WinTestError::Invalid(format!(
                "a bug becomes {status:?} only through a recorded re-test run, not by setting its status"
            )));
        }
        self.update_bug_status(id, status).await
    }

    async fn update_bug_status(&self, id: BugId, status: BugStatus) -> Result<BugReport> {
        let updated = sqlx::query("UPDATE bug_reports SET status=?, updated_at=? WHERE id=?")
            .bind(enum_str(&status)?)
            .bind(ts(aai_core::now()))
            .bind(id.to_string())
            .execute(&self.pool)
            .await?;
        if updated.rows_affected() == 0 {
            return Err(WinTestError::NotFound(format!("bug report {id}")));
        }
        self.get_bug(id)
            .await?
            .ok_or_else(|| WinTestError::NotFound(format!("bug report {id}")))
    }

    /// Link a later run to a bug as its re-test. A passing real-execution run
    /// marks the bug `Verified`; a failing one marks it `Reopened`. Anything
    /// else (a code review, a simulation, an errored or aborted run) is
    /// rejected and leaves the bug unchanged. The run must already be saved.
    pub async fn record_retest(&self, bug_id: BugId, run: &TestRun) -> Result<BugReport> {
        let outcome = retest_outcome(run)?;
        if self.get_bug(bug_id).await?.is_none() {
            return Err(WinTestError::NotFound(format!("bug report {bug_id}")));
        }
        // Trust the stored record, not the value handed in.
        let stored = self.get_run(run.id).await?.ok_or_else(|| {
            WinTestError::Invalid(format!("re-test run {} is not recorded", run.id))
        })?;
        if retest_outcome(&stored)? != outcome {
            return Err(WinTestError::Invalid(format!(
                "run {} does not match its stored record",
                run.id
            )));
        }
        sqlx::query(
            "INSERT INTO bug_retests (bug_id, run_id, outcome, created_at) VALUES (?,?,?,?)",
        )
        .bind(bug_id.to_string())
        .bind(run.id.to_string())
        .bind(enum_str(&outcome)?)
        .bind(ts(aai_core::now()))
        .execute(&self.pool)
        .await?;
        let status = match outcome {
            crate::bug::RetestOutcome::Verified => BugStatus::Verified,
            crate::bug::RetestOutcome::Reopened => BugStatus::Reopened,
        };
        self.update_bug_status(bug_id, status).await
    }

    /// The re-test history of a bug, oldest first.
    pub async fn retests(&self, bug_id: BugId) -> Result<Vec<Retest>> {
        let rows = sqlx::query("SELECT bug_id, run_id, outcome, created_at FROM bug_retests WHERE bug_id=? ORDER BY created_at, run_id")
            .bind(bug_id.to_string())
            .fetch_all(&self.pool)
            .await?;
        rows.iter()
            .map(|r| {
                Ok(Retest {
                    bug_id: parse_id("bug id", r.get("bug_id"))?,
                    run_id: parse_id("test run id", r.get("run_id"))?,
                    outcome: enum_parse(r.get("outcome"))?,
                    at: parse_ts(r.get("created_at"))?,
                })
            })
            .collect()
    }
}

fn bug_from_row(r: &SqliteRow) -> Result<BugReport> {
    let found_by: String = r.get("found_by");
    Ok(BugReport {
        id: parse_id("bug id", r.get("id"))?,
        run_id: parse_id("test run id", r.get("run_id"))?,
        found_by: TestKind::parse(&found_by).ok_or_else(|| corrupt("test kind", &found_by))?,
        title: r.get("title"),
        severity: enum_parse(r.get("severity"))?,
        status: enum_parse(r.get("status"))?,
        steps_to_reproduce: serde_json::from_str(r.get("steps_to_reproduce"))?,
        expected: r.get("expected"),
        actual: r.get("actual"),
        evidence: serde_json::from_str(r.get("evidence"))?,
        created_at: parse_ts(r.get("created_at"))?,
        updated_at: parse_ts(r.get("updated_at"))?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bug::{BugSeverity, RetestOutcome};
    use crate::evidence::test_support::{data, step};
    use crate::evidence::{DeclaredKind, EvidenceKind, RunStatus, StepOutcome};
    use crate::process::{ExitInfo, LaunchSpec};
    use crate::scenario::{EvidenceId, StepAction, TestStep};

    async fn store() -> EvidenceStore {
        EvidenceStore::new(&Db::open_in_memory().await.unwrap())
    }

    fn rich_run(status: RunStatus) -> TestRunData {
        let mut d = data(status);
        let shot = EvidenceFile {
            id: EvidenceId::new(),
            kind: EvidenceKind::Screenshot,
            label: "after copy".into(),
            path: "C:/evidence/01-after.png".into(),
            sha256: "ab".repeat(32),
            size_bytes: 4321,
            step_index: Some(1),
            // Stored with microsecond precision.
            created_at: parse_ts(&ts(aai_core::now())).unwrap(),
        };
        let mut failing = step(1, StepOutcome::Failed);
        failing.evidence = vec![shot.id];
        d.steps = vec![
            step(0, StepOutcome::Passed),
            failing,
            step(2, StepOutcome::Skipped),
        ];
        d.measurements = vec![
            Measurement::measured("cpu_percent_avg", 1.5, "%").at_step(0),
            Measurement::not_measured("fps_average", "fps", "no frame-time source is configured"),
        ];
        d.evidence = vec![shot];
        d.exit = Some(ExitInfo::classify(3, false));
        d.started_at = parse_ts(&ts(d.started_at)).unwrap();
        d.finished_at = parse_ts(&ts(d.finished_at)).unwrap();
        d
    }

    #[tokio::test]
    async fn runs_round_trip_with_steps_measurements_evidence_and_kind() {
        let store = store().await;
        let real = TestRun::real_execution(rich_run(RunStatus::Failed));
        store.save_run(&real).await.unwrap();
        let loaded = store.get_run(real.id).await.unwrap().unwrap();
        assert_eq!(loaded, real);
        assert_eq!(loaded.kind(), TestKind::RealExecution);
        assert_eq!(
            loaded.measurements[1].value, None,
            "not-measured survives as NULL, not 0"
        );
        assert_eq!(loaded.steps[1].evidence, vec![real.evidence[0].id]);
        assert!(loaded.exit.as_ref().unwrap().crashed());

        let review =
            TestRun::non_execution(DeclaredKind::CodeAnalysis, rich_run(RunStatus::Passed));
        store.save_run(&review).await.unwrap();
        assert_eq!(
            store.get_run(review.id).await.unwrap().unwrap().kind(),
            TestKind::CodeAnalysis
        );
        assert!(store.get_run(TestRunId::new()).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn a_recorded_run_cannot_be_overwritten() {
        let store = store().await;
        let original = rich_run(RunStatus::Failed);
        let real = TestRun::real_execution(original.clone());
        store.save_run(&real).await.unwrap();
        // Same id, but dressed up as a passed result.
        let mut doctored = original;
        doctored.status = RunStatus::Passed;
        let err = store
            .save_run(&TestRun::non_execution(DeclaredKind::Simulated, doctored))
            .await
            .unwrap_err();
        assert!(matches!(err, WinTestError::Invalid(_)), "{err:?}");
        let still = store.get_run(real.id).await.unwrap().unwrap();
        assert_eq!(still.status, RunStatus::Failed);
        assert_eq!(still.kind(), TestKind::RealExecution);
        assert_eq!(
            still.steps.len(),
            3,
            "the failed insert must not leave partial rows behind"
        );
    }

    #[tokio::test]
    async fn the_database_rejects_unknown_kinds() {
        let store = store().await;
        let r = sqlx::query(sqlx::AssertSqlSafe(format!(
            "INSERT INTO test_runs ({RUN_COLS}) VALUES ('x','totally_real','passed',NULL,'n',NULL,NULL,NULL,'{{}}',NULL,'s','t','t')"
        )))
        .execute(&store.pool)
        .await;
        assert!(r.is_err());
    }

    #[tokio::test]
    async fn runs_are_listed_by_task_scenario_and_kind() {
        let store = store().await;
        let a = TestRun::real_execution(rich_run(RunStatus::Passed));
        let mut b_data = rich_run(RunStatus::Passed);
        b_data.task_id = a.task_id;
        let b = TestRun::non_execution(DeclaredKind::Simulated, b_data);
        let c = TestRun::real_execution(rich_run(RunStatus::Failed));
        for run in [&a, &b, &c] {
            store.save_run(run).await.unwrap();
        }
        assert_eq!(
            store.list_runs(&RunFilter::default()).await.unwrap().len(),
            3
        );
        let by_task = store
            .list_runs(&RunFilter {
                task_id: a.task_id,
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(by_task.len(), 2);
        let real_for_task = store
            .list_runs(&RunFilter {
                task_id: a.task_id,
                kind: Some(TestKind::RealExecution),
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(
            real_for_task.iter().map(|r| r.id).collect::<Vec<_>>(),
            vec![a.id]
        );
        let by_scenario = store
            .list_runs(&RunFilter {
                scenario_id: c.scenario_id,
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(by_scenario[0].id, c.id);
        assert_eq!(
            store
                .list_runs(&RunFilter {
                    limit: Some(1),
                    ..Default::default()
                })
                .await
                .unwrap()
                .len(),
            1
        );
    }

    #[tokio::test]
    async fn scenarios_are_stored_and_updated() {
        let store = store().await;
        let mut s = TestScenario::new("smoke", LaunchSpec::new("app.exe"))
            .step(TestStep::new("start", StepAction::Launch));
        store.save_scenario(&s).await.unwrap();
        assert_eq!(store.get_scenario(s.id).await.unwrap().unwrap(), s);
        s.description = "now with a description".into();
        store.save_scenario(&s).await.unwrap();
        assert_eq!(store.list_scenarios().await.unwrap(), vec![s.clone()]);
        assert!(
            store
                .get_scenario(ScenarioId::new())
                .await
                .unwrap()
                .is_none()
        );
        let invalid = TestScenario::new("no steps", LaunchSpec::new("app.exe"));
        assert!(store.save_scenario(&invalid).await.is_err());
    }

    #[tokio::test]
    async fn bug_lifecycle_file_retest_verify_and_reopen() {
        let store = store().await;
        let failed = TestRun::real_execution(rich_run(RunStatus::Failed));
        let bug = BugReport::from_run(&failed).unwrap();
        // The finding run must be recorded first.
        assert!(store.file_bug(&bug).await.is_err());
        store.save_run(&failed).await.unwrap();
        store.file_bug(&bug).await.unwrap();
        assert_eq!(
            store.get_bug(bug.id).await.unwrap().unwrap(),
            BugReport {
                created_at: parse_ts(&ts(bug.created_at)).unwrap(),
                updated_at: parse_ts(&ts(bug.updated_at)).unwrap(),
                ..bug.clone()
            }
        );
        assert_eq!(
            bug.severity,
            BugSeverity::Critical,
            "exit code 3 without a harness kill is a crash"
        );
        assert_eq!(
            store.list_bugs(Some(BugStatus::Open)).await.unwrap().len(),
            1
        );

        // A code review cannot verify the fix.
        let review =
            TestRun::non_execution(DeclaredKind::CodeAnalysis, rich_run(RunStatus::Passed));
        store.save_run(&review).await.unwrap();
        assert!(store.record_retest(bug.id, &review).await.is_err());
        // Nor can the status be set to Verified by hand.
        assert!(
            store
                .set_bug_status(bug.id, BugStatus::Verified)
                .await
                .is_err()
        );
        // Nor can an unrecorded run.
        let unsaved = TestRun::real_execution(rich_run(RunStatus::Passed));
        assert!(store.record_retest(bug.id, &unsaved).await.is_err());
        assert_eq!(
            store.get_bug(bug.id).await.unwrap().unwrap().status,
            BugStatus::Open
        );

        // A failing real re-test reopens, a passing one verifies.
        let again = TestRun::real_execution(rich_run(RunStatus::Failed));
        store.save_run(&again).await.unwrap();
        assert_eq!(
            store.record_retest(bug.id, &again).await.unwrap().status,
            BugStatus::Reopened
        );
        let fixed = TestRun::real_execution(rich_run(RunStatus::Passed));
        store.save_run(&fixed).await.unwrap();
        assert_eq!(
            store.record_retest(bug.id, &fixed).await.unwrap().status,
            BugStatus::Verified
        );

        let history = store.retests(bug.id).await.unwrap();
        assert_eq!(
            history
                .iter()
                .map(|r| (r.run_id, r.outcome))
                .collect::<Vec<_>>(),
            vec![
                (again.id, RetestOutcome::Reopened),
                (fixed.id, RetestOutcome::Verified)
            ]
        );
        assert!(
            store
                .list_bugs(Some(BugStatus::Open))
                .await
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            store
                .set_bug_status(bug.id, BugStatus::Closed)
                .await
                .unwrap()
                .status,
            BugStatus::Closed
        );
        assert!(matches!(
            store.record_retest(BugId::new(), &fixed).await,
            Err(WinTestError::NotFound(_))
        ));
        assert!(matches!(
            store.set_bug_status(BugId::new(), BugStatus::Closed).await,
            Err(WinTestError::NotFound(_))
        ));
    }
}
