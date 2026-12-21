//! Owner notes: steering a run without stopping it.
//!
//! A note is stored as `queued`. The engine takes the queued notes of a run
//! at its next step boundary and, in one transaction per note, appends the
//! note to the transcript as an owner message and marks it `delivered` with
//! the step and transcript position. A note for a task is taken by whichever
//! run of that task reaches a step boundary first, so a note sent between
//! runs waits for the next run. A note sent to a run without a task is for
//! that run only.
//!
//! A note is text for the model. Nothing here touches grants, budgets,
//! approvals or the plan gate, and the engine never reads a note back as
//! anything but a message.

use super::*;
use chrono::{DateTime, Utc};

/// Longest note accepted, in characters.
pub const MAX_NOTE_CHARS: usize = 16_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoteStatus {
    /// Waiting for a step boundary of a run that may take it.
    Queued,
    /// In a run's transcript.
    Delivered,
}

/// Where a note came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoteChannel {
    Desk,
    Phone,
    /// A message written in the team chat: it reaches the run as that
    /// message, not as a note about the work.
    Chat,
}

/// A note to send. The caller has checked who sends it.
#[derive(Debug, Clone)]
pub struct NewNote {
    pub task_id: Option<TaskId>,
    pub run_id: Option<RunId>,
    pub body: String,
    /// The verified person who sent it, e.g. `user <id>`.
    pub sent_by: String,
    /// How the employee is told who writes, when it is not the owner.
    pub sender: Option<String>,
    pub channel: NoteChannel,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OwnerNote {
    pub id: String,
    pub task_id: Option<TaskId>,
    pub run_id: Option<RunId>,
    pub body: String,
    pub sent_by: String,
    /// `None`: the owner.
    pub sender: Option<String>,
    pub channel: NoteChannel,
    pub sent_at: DateTime<Utc>,
    pub status: NoteStatus,
    pub delivered_run_id: Option<RunId>,
    /// Model turns the run had taken when it read the note.
    pub delivered_step: Option<u32>,
    pub delivered_seq: Option<i64>,
    pub delivered_at: Option<DateTime<Utc>>,
}

fn check_note_body(body: &str) -> Result<(), RuntimeError> {
    if body.is_empty() {
        return Err(RuntimeError::InvalidNote("the note is empty".into()));
    }
    if body.chars().count() > MAX_NOTE_CHARS {
        return Err(RuntimeError::InvalidNote(format!(
            "the note is longer than {MAX_NOTE_CHARS} characters"
        )));
    }
    Ok(())
}

/// The columns `note_from` reads, as a literal so queries stay `&'static str`.
macro_rules! note_cols {
    () => {
        "id, task_id, run_id, body, sent_by, sender, channel, sent_at, status, \
         delivered_run_id, delivered_step, delivered_seq, delivered_at"
    };
}

impl RunStore {
    /// Store a note as queued. Refused when it is empty, too long, or names
    /// neither a task nor a run.
    pub async fn add_note(&self, n: &NewNote) -> Result<OwnerNote, RuntimeError> {
        let body = n.body.trim();
        check_note_body(body)?;
        if n.task_id.is_none() && n.run_id.is_none() {
            return Err(RuntimeError::InvalidNote(
                "a note needs a task or a run".into(),
            ));
        }
        let note = OwnerNote {
            id: aai_core::id::EventId::new().to_string(),
            task_id: n.task_id,
            run_id: n.run_id,
            body: body.to_string(),
            sent_by: n.sent_by.clone(),
            sender: n.sender.clone(),
            channel: n.channel,
            sent_at: aai_core::now(),
            status: NoteStatus::Queued,
            delivered_run_id: None,
            delivered_step: None,
            delivered_seq: None,
            delivered_at: None,
        };
        sqlx::query(
            "INSERT INTO owner_notes (id, task_id, run_id, body, sent_by, sender, channel, sent_at, status)
             VALUES (?,?,?,?,?,?,?,?,'queued')",
        )
        .bind(&note.id)
        .bind(note.task_id.map(|t| t.to_string()))
        .bind(note.run_id.map(|r| r.to_string()))
        .bind(&note.body)
        .bind(&note.sent_by)
        .bind(&note.sender)
        .bind(enum_str(&note.channel)?)
        .bind(ts(note.sent_at))
        .execute(&self.pool)
        .await?;
        Ok(note)
    }

    /// Take back a note no run has read. `false` when one has (or it does
    /// not exist): it then stays as it is.
    pub async fn withdraw_note(&self, id: &str) -> Result<bool, RuntimeError> {
        let gone = sqlx::query("DELETE FROM owner_notes WHERE id=? AND status='queued'")
            .bind(id)
            .execute(&self.pool)
            .await?
            .rows_affected();
        Ok(gone > 0)
    }

    /// Change a note no run has read; it keeps its place. `false` when one has.
    pub async fn rewrite_note(&self, id: &str, body: &str) -> Result<bool, RuntimeError> {
        let body = body.trim();
        check_note_body(body)?;
        let changed = sqlx::query("UPDATE owner_notes SET body=? WHERE id=? AND status='queued'")
            .bind(body)
            .bind(id)
            .execute(&self.pool)
            .await?
            .rows_affected();
        Ok(changed > 0)
    }

    /// Queued notes that `run` may take, oldest first: those for its task,
    /// and those sent to it that have no task.
    pub async fn queued_notes(&self, run: &Run) -> Result<Vec<OwnerNote>, RuntimeError> {
        let rows = sqlx::query(concat!(
            "SELECT ",
            note_cols!(),
            " FROM owner_notes
             WHERE status='queued' AND (task_id = ?1 OR (task_id IS NULL AND run_id = ?2))
             ORDER BY sent_at, id"
        ))
        .bind(run.task_id.map(|t| t.to_string()))
        .bind(run.id.to_string())
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(note_from).collect()
    }

    /// In one transaction: mark `note` delivered to `run` at `step` and
    /// append `message` to the run's transcript. `None` when the note was no
    /// longer queued as it was read (another run took it, or it was changed
    /// or taken back meanwhile); nothing is appended then.
    pub(crate) async fn deliver_note(
        &self,
        note: &OwnerNote,
        run: RunId,
        step: u32,
        message: &Message,
    ) -> Result<Option<i64>, RuntimeError> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let at = ts(aai_core::now());
        let taken = sqlx::query(
            "UPDATE owner_notes SET status='delivered', delivered_run_id=?, delivered_step=?, delivered_at=?
             WHERE id=? AND status='queued' AND body=?",
        )
        .bind(run.to_string())
        .bind(i64::from(step))
        .bind(&at)
        .bind(&note.id)
        .bind(&note.body)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if taken == 0 {
            return Ok(None);
        }
        let (seq,): (i64,) = sqlx::query_as(
            "INSERT INTO run_messages (run_id, seq, message, at)
             VALUES (?1, (SELECT COALESCE(MAX(seq), -1) + 1 FROM run_messages WHERE run_id = ?1), ?2, ?3) RETURNING seq",
        )
        .bind(run.to_string())
        .bind(serde_json::to_string(message)?)
        .bind(&at)
        .fetch_one(&mut *tx)
        .await?;
        sqlx::query("UPDATE owner_notes SET delivered_seq=? WHERE id=?")
            .bind(seq)
            .bind(&note.id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(Some(seq))
    }

    /// The notes of a task, oldest first.
    pub async fn task_notes(&self, task: TaskId) -> Result<Vec<OwnerNote>, RuntimeError> {
        let rows = sqlx::query(concat!(
            "SELECT ",
            note_cols!(),
            " FROM owner_notes WHERE task_id=? ORDER BY sent_at, id"
        ))
        .bind(task.to_string())
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(note_from).collect()
    }

    /// The notes a run read, and those still queued that it may take,
    /// oldest first.
    pub async fn run_notes(&self, run: &Run) -> Result<Vec<OwnerNote>, RuntimeError> {
        let rows = sqlx::query(concat!(
            "SELECT ",
            note_cols!(),
            " FROM owner_notes
             WHERE delivered_run_id = ?2
                OR (status='queued' AND (task_id = ?1 OR (task_id IS NULL AND run_id = ?2)))
             ORDER BY sent_at, id"
        ))
        .bind(run.task_id.map(|t| t.to_string()))
        .bind(run.id.to_string())
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(note_from).collect()
    }
}

impl RunStore {
    /// Where the message at `seq` stands in the run's transcript as
    /// [`RunStore::messages`] returns it; `None` if it is not there any more
    /// (a rewind cut it off).
    pub async fn transcript_index(
        &self,
        run: RunId,
        seq: i64,
    ) -> Result<Option<usize>, RuntimeError> {
        let (exists, before): (i64, i64) = sqlx::query_as(
            "SELECT EXISTS(SELECT 1 FROM run_messages WHERE run_id=?1 AND seq=?2),
                    (SELECT COUNT(*) FROM run_messages WHERE run_id=?1 AND seq<?2)",
        )
        .bind(run.to_string())
        .bind(seq)
        .fetch_one(&self.pool)
        .await?;
        Ok((exists == 1).then_some(before as usize))
    }
}

fn note_from(r: &sqlx::sqlite::SqliteRow) -> Result<OwnerNote, RuntimeError> {
    let opt = |col: &str| -> Option<String> { r.get(col) };
    let step: Option<i64> = r.get("delivered_step");
    Ok(OwnerNote {
        id: r.get("id"),
        task_id: opt("task_id")
            .map(|s| s.parse().map_err(|_| corrupt("task id", &s)))
            .transpose()?,
        run_id: opt("run_id")
            .map(|s| s.parse().map_err(|_| corrupt("run id", &s)))
            .transpose()?,
        body: r.get("body"),
        sent_by: r.get("sent_by"),
        sender: r.get("sender"),
        channel: enum_parse(r.get("channel"))?,
        sent_at: parse_ts(r.get("sent_at"))?,
        status: enum_parse(r.get("status"))?,
        delivered_run_id: opt("delivered_run_id")
            .map(|s| s.parse().map_err(|_| corrupt("run id", &s)))
            .transpose()?,
        delivered_step: step
            .map(|v| u32::try_from(v).map_err(|_| corrupt("delivered_step", &v.to_string())))
            .transpose()?,
        delivered_seq: r.get("delivered_seq"),
        delivered_at: opt("delivered_at").map(|s| parse_ts(&s)).transpose()?,
    })
}
