//! Lesson occurrences and the per-employee learning setting (migration 0025).

use super::*;

impl Store {
    /// Record that a review taught (or re-taught) a lesson. With a
    /// `decision_ref`, a second row for the same employee, task, decision and
    /// signal is ignored; returns whether a row was written.
    pub async fn insert_lesson_occurrence(
        &self,
        memory: MemoryId,
        employee: EmployeeId,
        o: &LessonOccurrence,
    ) -> Result<bool> {
        let r = sqlx::query(
            "INSERT OR IGNORE INTO memory_lesson_occurrences \
             (memory_id, employee_id, signal, task_id, decision_ref, reviewer, note, recorded_at) \
             VALUES (?,?,?,?,?,?,?,?)",
        )
        .bind(memory.to_string())
        .bind(employee.to_string())
        .bind(o.signal.as_str())
        .bind(o.task.map(|t| t.to_string()))
        .bind(o.decision_ref.as_deref())
        .bind(serde_json::to_string(&o.reviewer)?)
        .bind(o.note.as_deref())
        .bind(ts(o.recorded_at))
        .execute(&self.pool)
        .await?;
        Ok(r.rows_affected() > 0)
    }

    /// The lesson an already-recorded review decision went into, if any.
    pub async fn lesson_for_decision(
        &self,
        employee: EmployeeId,
        task: TaskId,
        decision_ref: &str,
        signal: LessonSignal,
    ) -> Result<Option<MemoryId>> {
        let id: Option<String> = sqlx::query_scalar(
            "SELECT memory_id FROM memory_lesson_occurrences \
             WHERE employee_id = ? AND task_id = ? AND decision_ref = ? AND signal = ? LIMIT 1",
        )
        .bind(employee.to_string())
        .bind(task.to_string())
        .bind(decision_ref)
        .bind(signal.as_str())
        .fetch_optional(&self.pool)
        .await?;
        id.map(parse_id).transpose()
    }

    /// Occurrences of the given lessons, oldest first.
    pub async fn lesson_occurrences(
        &self,
        ids: &[MemoryId],
    ) -> Result<Vec<(MemoryId, LessonOccurrence)>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let sql = format!(
            "SELECT memory_id, signal, task_id, decision_ref, reviewer, note, recorded_at \
             FROM memory_lesson_occurrences WHERE memory_id IN ({}) ORDER BY seq",
            vec!["?"; ids.len()].join(",")
        );
        let mut q = sqlx::query(sqlx::AssertSqlSafe(sql));
        for id in ids {
            q = q.bind(id.to_string());
        }
        let rows = q.fetch_all(&self.pool).await?;
        rows.iter()
            .map(|r| {
                let signal: String = r.try_get("signal")?;
                let task: Option<String> = r.try_get("task_id")?;
                let reviewer: String = r.try_get("reviewer")?;
                Ok((
                    parse_id(r.try_get("memory_id")?)?,
                    LessonOccurrence {
                        signal: LessonSignal::parse(&signal).ok_or_else(|| {
                            StorageError::Corrupt(format!("lesson signal {signal:?}"))
                        })?,
                        task: task
                            .map(|t| {
                                t.parse::<uuid::Uuid>()
                                    .map(TaskId::from)
                                    .map_err(|_| StorageError::Corrupt(format!("task id {t:?}")))
                            })
                            .transpose()?,
                        decision_ref: r.try_get("decision_ref")?,
                        reviewer: serde_json::from_str(&reviewer)?,
                        note: r.try_get("note")?,
                        recorded_at: parse_ts(r.try_get("recorded_at")?)?,
                    },
                ))
            })
            .collect()
    }

    /// The stored learning switch of an employee; `None` when never set.
    pub async fn learning_setting(&self, employee: EmployeeId) -> Result<Option<bool>> {
        let v: Option<i64> = sqlx::query_scalar(
            "SELECT enabled FROM employee_learning_settings WHERE employee_id = ?",
        )
        .bind(employee.to_string())
        .fetch_optional(&self.pool)
        .await?;
        Ok(v.map(|v| v != 0))
    }

    pub async fn set_learning_setting(
        &self,
        employee: EmployeeId,
        enabled: bool,
        updated_by: &str,
        now: DateTime<Utc>,
    ) -> Result<()> {
        sqlx::query(
            "INSERT INTO employee_learning_settings (employee_id, enabled, updated_at, updated_by) \
             VALUES (?,?,?,?) ON CONFLICT(employee_id) DO UPDATE SET \
             enabled = excluded.enabled, updated_at = excluded.updated_at, updated_by = excluded.updated_by",
        )
        .bind(employee.to_string())
        .bind(i64::from(enabled))
        .bind(ts(now))
        .bind(updated_by)
        .execute(&self.pool)
        .await?;
        Ok(())
    }
}
