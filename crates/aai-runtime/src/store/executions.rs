//! Tool execution records: begin, finish, hold and resolve.

use super::*;
use aai_gateway::ContentPart;

impl RunStore {
    // ---- tool executions ------------------------------------------------

    /// Record that a call is about to run. Returns the existing record instead
    /// if this call id was already recorded for the run.
    pub async fn begin_execution(
        &self,
        e: &ToolExecution,
    ) -> Result<Option<ToolExecution>, RuntimeError> {
        let inserted = sqlx::query(
            "INSERT INTO tool_executions (run_id, call_id, tool, arguments, effect, status, started_at)
             VALUES (?,?,?,?,?,?,?) ON CONFLICT(run_id, call_id) DO NOTHING",
        )
        .bind(e.run_id.to_string())
        .bind(&e.call_id)
        .bind(&e.tool)
        .bind(e.arguments.to_string())
        .bind(enum_str(&e.effect)?)
        .bind(enum_str(&ExecutionStatus::Started)?)
        .bind(ts(e.started_at))
        .execute(&self.pool)
        .await?
        .rows_affected();
        if inserted == 1 {
            Ok(None)
        } else {
            self.execution(e.run_id, &e.call_id).await
        }
    }

    pub async fn finish_execution(
        &self,
        run: RunId,
        call_id: &str,
        status: ExecutionStatus,
        out: Option<&crate::tools::ToolOutput>,
    ) -> Result<(), RuntimeError> {
        sqlx::query("UPDATE tool_executions SET status=?, result=?, finished_at=? WHERE run_id=? AND call_id=?")
            .bind(enum_str(&status)?)
            .bind(out.map(serde_json::to_string).transpose()?)
            .bind(ts(aai_core::now()))
            .bind(run.to_string())
            .bind(call_id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn execution(
        &self,
        run: RunId,
        call_id: &str,
    ) -> Result<Option<ToolExecution>, RuntimeError> {
        let row = sqlx::query("SELECT * FROM tool_executions WHERE run_id=? AND call_id=?")
            .bind(run.to_string())
            .bind(call_id)
            .fetch_optional(&self.pool)
            .await?;
        row.as_ref().map(exec_from).transpose()
    }

    pub async fn executions(&self, run: RunId) -> Result<Vec<ToolExecution>, RuntimeError> {
        let rows = sqlx::query(
            "SELECT * FROM tool_executions WHERE run_id=? ORDER BY started_at, call_id",
        )
        .bind(run.to_string())
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(exec_from).collect()
    }

    /// Mark a call that has just returned "held for approval". Only a call
    /// still `Started` (or `Uncertain`, for a repeated read) is changed;
    /// returns whether it was.
    pub async fn hold_execution(
        &self,
        run: RunId,
        call_id: &str,
        out: &crate::tools::ToolOutput,
    ) -> Result<bool, RuntimeError> {
        let n = sqlx::query("UPDATE tool_executions SET status=?, result=? WHERE run_id=? AND call_id=? AND status IN (?,?)")
            .bind(enum_str(&ExecutionStatus::AwaitingApproval)?)
            .bind(serde_json::to_string(out)?)
            .bind(run.to_string())
            .bind(call_id)
            .bind(enum_str(&ExecutionStatus::Started)?)
            .bind(enum_str(&ExecutionStatus::Uncertain)?)
            .execute(&self.pool)
            .await?
            .rows_affected();
        Ok(n == 1)
    }

    /// Put `masked` in place of a call's arguments, in the transcript and in
    /// its execution record: the originals held a secret.
    pub async fn mask_call(
        &self,
        run: RunId,
        call_id: &str,
        masked: &serde_json::Value,
    ) -> Result<(), RuntimeError> {
        let mut tx = self.pool.begin().await?;
        sqlx::query("UPDATE tool_executions SET arguments=? WHERE run_id=? AND call_id=?")
            .bind(serde_json::to_string(masked)?)
            .bind(run.to_string())
            .bind(call_id)
            .execute(&mut *tx)
            .await?;
        let rows: Vec<(i64, String)> = sqlx::query_as(
            "SELECT seq, message FROM run_messages WHERE run_id=? ORDER BY seq DESC",
        )
        .bind(run.to_string())
        .fetch_all(&mut *tx)
        .await?;
        for (seq, text) in rows {
            let mut message: Message = serde_json::from_str(&text)?;
            let mut found = false;
            for part in &mut message.content {
                if let ContentPart::ToolCall { id, arguments, .. } = part
                    && id == call_id
                {
                    *arguments = masked.clone();
                    found = true;
                }
            }
            if found {
                sqlx::query("UPDATE run_messages SET message=? WHERE run_id=? AND seq=?")
                    .bind(serde_json::to_string(&message)?)
                    .bind(run.to_string())
                    .bind(seq)
                    .execute(&mut *tx)
                    .await?;
                break;
            }
        }
        tx.commit().await?;
        Ok(())
    }

    /// The run's call held for approval `approval_id`, if it is still held.
    pub async fn held_execution(
        &self,
        run: RunId,
        approval_id: &str,
    ) -> Result<Option<ToolExecution>, RuntimeError> {
        let row = sqlx::query("SELECT * FROM tool_executions WHERE run_id=? AND status=? AND json_extract(result, '$.held_for_approval')=?")
            .bind(run.to_string())
            .bind(enum_str(&ExecutionStatus::AwaitingApproval)?)
            .bind(approval_id)
            .fetch_optional(&self.pool)
            .await?;
        row.as_ref().map(exec_from).transpose()
    }

    /// Record the decided outcome of a held call. Only a call still
    /// `AwaitingApproval` is changed, so a decision is applied at most once;
    /// returns whether it was applied.
    pub async fn resolve_held_execution(
        &self,
        run: RunId,
        call_id: &str,
        status: ExecutionStatus,
        out: &crate::tools::ToolOutput,
    ) -> Result<bool, RuntimeError> {
        let n = sqlx::query("UPDATE tool_executions SET status=?, result=?, finished_at=? WHERE run_id=? AND call_id=? AND status=?")
            .bind(enum_str(&status)?)
            .bind(serde_json::to_string(out)?)
            .bind(ts(aai_core::now()))
            .bind(run.to_string())
            .bind(call_id)
            .bind(enum_str(&ExecutionStatus::AwaitingApproval)?)
            .execute(&self.pool)
            .await?
            .rows_affected();
        Ok(n == 1)
    }

    /// Calls that were started but never finished become `Uncertain`.
    /// Returns how many were found.
    pub async fn mark_started_uncertain(&self, run: RunId) -> Result<u64, RuntimeError> {
        Ok(sqlx::query(
            "UPDATE tool_executions SET status='uncertain' WHERE run_id=? AND status='started'",
        )
        .bind(run.to_string())
        .execute(&self.pool)
        .await?
        .rows_affected())
    }
}

pub(super) fn exec_from(r: &sqlx::sqlite::SqliteRow) -> Result<ToolExecution, RuntimeError> {
    let run: String = r.get("run_id");
    Ok(ToolExecution {
        run_id: run.parse().map_err(|_| corrupt("run id", &run))?,
        call_id: r.get("call_id"),
        tool: r.get("tool"),
        arguments: serde_json::from_str(r.get("arguments"))?,
        effect: enum_parse(r.get("effect"))?,
        status: enum_parse(r.get("status"))?,
        result: r
            .get::<Option<String>, _>("result")
            .map(|s| serde_json::from_str(&s))
            .transpose()?,
        started_at: parse_ts(r.get("started_at"))?,
        finished_at: r
            .get::<Option<String>, _>("finished_at")
            .map(|s| parse_ts(&s))
            .transpose()?,
    })
}
