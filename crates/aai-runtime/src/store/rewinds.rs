//! Rewinding a run's transcript to step N, keeping the cut-off part.
//!
//! Step N is the run's N-th model turn (assistant message). Rewinding to it
//! keeps the transcript up to the end of that step, tool results included,
//! and cuts everything from the next model turn on. The cut-off messages,
//! the tool execution records of their calls and the run state before the
//! rewind are archived in `run_rewinds`: nothing is deleted without a copy.

use super::*;
use aai_gateway::{ContentPart, Role};
use chrono::{DateTime, Utc};
use std::collections::HashSet;

/// One transcript message with its place and time.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArchivedMessage {
    pub seq: i64,
    pub message: Message,
    pub at: DateTime<Utc>,
}

/// What a rewind cut off.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RewindArchive {
    pub messages: Vec<ArchivedMessage>,
    /// Records of the cut-off tool calls: what ran, including side effects
    /// outside the workspace that no rewind can take back.
    pub executions: Vec<ToolExecution>,
    pub status: AgentStatus,
    pub state: RunState,
}

/// A rewind of a run, with the archived branch it cut off.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Rewind {
    pub id: String,
    pub run_id: RunId,
    pub to_step: u32,
    pub from_step: u32,
    pub cut_from_seq: i64,
    pub instruction: Option<String>,
    pub requested_by: String,
    pub archived: RewindArchive,
    pub at: DateTime<Utc>,
}

/// What rewinding to `to_step` would cut off (nothing is changed).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RewindPlan {
    pub to_step: u32,
    pub from_step: u32,
    pub cut_from_seq: i64,
    /// Messages that would move to the archive.
    pub messages: usize,
    /// Tool calls of the cut-off steps, as recorded.
    pub executions: Vec<ToolExecution>,
}

/// Where the cut falls: the sequence number of the model turn after
/// `to_step`, the steps there are, and the call ids of the cut-off turns.
fn cut_point(
    messages: &[(i64, Message, DateTime<Utc>)],
    to_step: u32,
) -> Result<(i64, u32, HashSet<String>), RuntimeError> {
    let turns: Vec<usize> = messages
        .iter()
        .enumerate()
        .filter(|(_, (_, m, _))| m.role == Role::Assistant)
        .map(|(i, _)| i)
        .collect();
    let from_step = u32::try_from(turns.len())
        .map_err(|_| RuntimeError::Corrupt("too many steps in the transcript".into()))?;
    let Some(&first_cut) = turns.get(to_step as usize) else {
        return Err(RuntimeError::CannotRewind(format!(
            "the run has taken {from_step} step(s), so there is nothing after step {to_step} to rewind"
        )));
    };
    let calls = messages[first_cut..]
        .iter()
        .filter(|(_, m, _)| m.role == Role::Assistant)
        .flat_map(|(_, m, _)| &m.content)
        .filter_map(|p| match p {
            ContentPart::ToolCall { id, .. } => Some(id.clone()),
            _ => None,
        })
        .collect();
    Ok((messages[first_cut].0, from_step, calls))
}

async fn load_messages<'e, E>(
    exec: E,
    run: RunId,
) -> Result<Vec<(i64, Message, DateTime<Utc>)>, RuntimeError>
where
    E: sqlx::Executor<'e, Database = sqlx::Sqlite>,
{
    let rows: Vec<(i64, String, String)> =
        sqlx::query_as("SELECT seq, message, at FROM run_messages WHERE run_id=? ORDER BY seq")
            .bind(run.to_string())
            .fetch_all(exec)
            .await?;
    rows.into_iter()
        .map(|(seq, m, at)| Ok((seq, serde_json::from_str(&m)?, parse_ts(&at)?)))
        .collect()
}

impl RunStore {
    /// What rewinding `run` to `to_step` would cut off.
    pub async fn plan_rewind(&self, run: RunId, to_step: u32) -> Result<RewindPlan, RuntimeError> {
        let messages = load_messages(&self.pool, run).await?;
        let (cut_from_seq, from_step, calls) = cut_point(&messages, to_step)?;
        let executions = self
            .executions(run)
            .await?
            .into_iter()
            .filter(|e| calls.contains(&e.call_id))
            .collect();
        Ok(RewindPlan {
            to_step,
            from_step,
            cut_from_seq,
            messages: messages.iter().filter(|m| m.0 >= cut_from_seq).count(),
            executions,
        })
    }

    /// In one transaction: archive and cut the transcript after `to_step`
    /// and the execution records of the cut-off calls, save `run` (already
    /// updated by the caller for its new place), and append `notice` as the
    /// first message after the cut.
    pub(crate) async fn apply_rewind(
        &self,
        run: &mut Run,
        before: (AgentStatus, RunState),
        to_step: u32,
        instruction: Option<String>,
        requested_by: &str,
        notice: &Message,
    ) -> Result<Rewind, RuntimeError> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let messages = load_messages(&mut *tx, run.id).await?;
        let (cut_from_seq, from_step, calls) = cut_point(&messages, to_step)?;
        let rows = sqlx::query(
            "SELECT * FROM tool_executions WHERE run_id=? ORDER BY started_at, call_id",
        )
        .bind(run.id.to_string())
        .fetch_all(&mut *tx)
        .await?;
        let mut executions = Vec::new();
        for row in &rows {
            let e = executions::exec_from(row)?;
            if calls.contains(&e.call_id) {
                executions.push(e);
            }
        }
        let at = aai_core::now();
        let rewind = Rewind {
            id: aai_core::id::EventId::new().to_string(),
            run_id: run.id,
            to_step,
            from_step,
            cut_from_seq,
            instruction,
            requested_by: requested_by.to_string(),
            archived: RewindArchive {
                messages: messages
                    .into_iter()
                    .filter(|m| m.0 >= cut_from_seq)
                    .map(|(seq, message, at)| ArchivedMessage { seq, message, at })
                    .collect(),
                executions,
                status: before.0,
                state: before.1,
            },
            at,
        };
        sqlx::query(
            "INSERT INTO run_rewinds (id, run_id, to_step, from_step, cut_from_seq, instruction, requested_by, archived, at)
             VALUES (?,?,?,?,?,?,?,?,?)",
        )
        .bind(&rewind.id)
        .bind(run.id.to_string())
        .bind(i64::from(to_step))
        .bind(i64::from(from_step))
        .bind(cut_from_seq)
        .bind(rewind.instruction.as_deref())
        .bind(requested_by)
        .bind(serde_json::to_string(&rewind.archived)?)
        .bind(ts(at))
        .execute(&mut *tx)
        .await?;
        sqlx::query("DELETE FROM run_messages WHERE run_id=? AND seq>=?")
            .bind(run.id.to_string())
            .bind(cut_from_seq)
            .execute(&mut *tx)
            .await?;
        for e in &rewind.archived.executions {
            sqlx::query("DELETE FROM tool_executions WHERE run_id=? AND call_id=?")
                .bind(run.id.to_string())
                .bind(&e.call_id)
                .execute(&mut *tx)
                .await?;
        }
        sqlx::query("INSERT INTO run_messages (run_id, seq, message, at) VALUES (?,?,?,?)")
            .bind(run.id.to_string())
            .bind(cut_from_seq)
            .bind(serde_json::to_string(notice)?)
            .bind(ts(at))
            .execute(&mut *tx)
            .await?;
        run.updated_at = at;
        let n = sqlx::query(
            "UPDATE agent_runs SET status=?, state=?, updated_at=?, finished_at=? WHERE id=?",
        )
        .bind(enum_str(&run.status)?)
        .bind(serde_json::to_string(&run.state)?)
        .bind(ts(run.updated_at))
        .bind(run.finished_at.map(ts))
        .bind(run.id.to_string())
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if n == 0 {
            return Err(RuntimeError::RunNotFound(run.id));
        }
        tx.commit().await?;
        Ok(rewind)
    }

    /// Every rewind of the run with its archived branch, oldest first.
    pub async fn rewinds(&self, run: RunId) -> Result<Vec<Rewind>, RuntimeError> {
        let rows = sqlx::query(
            "SELECT id, to_step, from_step, cut_from_seq, instruction, requested_by, archived, at
             FROM run_rewinds WHERE run_id=? ORDER BY at, id",
        )
        .bind(run.to_string())
        .fetch_all(&self.pool)
        .await?;
        rows.iter()
            .map(|r| {
                let step = |col: &str| -> Result<u32, RuntimeError> {
                    let v: i64 = r.get(col);
                    u32::try_from(v).map_err(|_| corrupt(col, &v.to_string()))
                };
                Ok(Rewind {
                    id: r.get("id"),
                    run_id: run,
                    to_step: step("to_step")?,
                    from_step: step("from_step")?,
                    cut_from_seq: r.get("cut_from_seq"),
                    instruction: r.get("instruction"),
                    requested_by: r.get("requested_by"),
                    archived: serde_json::from_str(r.get("archived"))?,
                    at: parse_ts(r.get("at"))?,
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn msgs(roles: &[(Role, &[&str])]) -> Vec<(i64, Message, DateTime<Utc>)> {
        roles
            .iter()
            .enumerate()
            .map(|(i, (role, calls))| {
                let content = calls
                    .iter()
                    .map(|c| ContentPart::ToolCall {
                        id: (*c).to_string(),
                        name: "fs_write".into(),
                        arguments: serde_json::json!({}),
                    })
                    .collect();
                (
                    i as i64,
                    Message {
                        role: *role,
                        content,
                    },
                    Utc::now(),
                )
            })
            .collect()
    }

    #[test]
    fn the_cut_falls_on_the_turn_after_the_step() {
        let m = msgs(&[
            (Role::User, &[]),
            (Role::Assistant, &["a"]),
            (Role::Tool, &[]),
            (Role::Assistant, &["b", "c"]),
            (Role::Tool, &[]),
            (Role::Assistant, &[]),
        ]);
        let (seq, steps, calls) = cut_point(&m, 1).unwrap();
        assert_eq!((seq, steps), (3, 3));
        assert_eq!(calls, HashSet::from(["b".to_string(), "c".to_string()]));
        let (seq, _, calls) = cut_point(&m, 0).unwrap();
        assert_eq!(seq, 1);
        assert_eq!(calls.len(), 3);
        assert!(matches!(
            cut_point(&m, 3),
            Err(RuntimeError::CannotRewind(_))
        ));
    }
}
