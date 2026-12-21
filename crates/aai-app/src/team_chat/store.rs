//! What happened to each message the owner sent, and the replies it led to
//! (migration 0084). The messages are in aai-comms.

use crate::cli_chat::CliChatAnswer;
use aai_comms::{CommsError, Participant};
use aai_core::id::{CompanyId, EmployeeId, MessageId, RunId, TaskId};
use aai_core::{CoreError, CoreResult};
use aai_runtime::{AgentStatus, ModelRef, NewNote};
use aai_storage::sqlx::{self, Row, SqlitePool, sqlite::SqliteRow};
use aai_storage::{StorageError, parse_ts, ts};
use chrono::{DateTime, Utc};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Delivery {
    Waiting,
    Held,
    InRun,
    Answering,
    Delivered,
}

impl Delivery {
    fn as_str(self) -> &'static str {
        match self {
            Self::Waiting => "waiting",
            Self::Held => "held",
            Self::InRun => "in_run",
            Self::Answering => "answering",
            Self::Delivered => "delivered",
        }
    }
}

/// How a reply stands, or ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReplyState {
    Working,
    /// Unfinished: `reason` says what it waits for.
    Waiting,
    Done,
    /// Ended without finishing: `reason` says why.
    Stopped,
}

impl ReplyState {
    fn as_str(self) -> &'static str {
        match self {
            Self::Working => "working",
            Self::Waiting => "waiting",
            Self::Done => "done",
            Self::Stopped => "stopped",
        }
    }
    pub(super) fn is_open(self) -> bool {
        matches!(self, Self::Working | Self::Waiting)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReplyPath {
    /// A task run on AmericanAI's own engine.
    Engine,
    /// The employee's external agent program.
    Cli,
}

/// What an external agent program reported for one answer, kept like
/// `ext_run_usage`: apart from billed spend, but counted in the limits.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ReplyUsage {
    pub agent_id: String,
    /// `None` where the program reported nothing.
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub cache_read_tokens: Option<u64>,
    pub cache_write_tokens: Option<u64>,
    /// The program's own estimate at API list prices. Not what the owner
    /// was billed.
    pub api_list_price_usd: Option<f64>,
    pub duration_ms: u64,
    /// Always `true`: an answer's reported tokens count in the app's token
    /// limits (unknown when not reported), and its cost counts as unknown
    /// in the money limits (`aai-budget` reads `chat_replies`).
    pub counted_in_limits: bool,
}

impl ReplyUsage {
    pub(super) fn of(answer: &CliChatAnswer) -> Self {
        let u = answer.usage.clone().unwrap_or_default();
        Self {
            agent_id: answer.agent_id.clone(),
            input_tokens: u.input_tokens,
            output_tokens: u.output_tokens,
            cache_read_tokens: u.cache_read_tokens,
            cache_write_tokens: u.cache_write_tokens,
            api_list_price_usd: u.reported_cost_usd,
            duration_ms: answer.latency_ms,
            counted_in_limits: true,
        }
    }
}

/// What the owner has to do before a held message can go out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChatNeed {
    /// Allow the employee's program to answer in the chat (`team_chat_allow`).
    Allow,
    /// Sign in to the employee's program.
    SignIn,
    /// Install it.
    Install,
}

impl ChatNeed {
    fn as_str(self) -> &'static str {
        match self {
            Self::Allow => "allow",
            Self::SignIn => "sign_in",
            Self::Install => "install",
        }
    }
}

/// Why a message waits or is held, as a code the screens put into words.
/// The `reason` beside it is the app's own text, in English, for detail.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HoldCause {
    EmergencyStop,
    /// The employee or the company is paused.
    Paused,
    /// The company's work is stopped.
    CompanyStopped,
    /// The employee no longer works here.
    Left,
    /// The employee is suspended.
    Suspended,
    /// Starting employees from the chat is switched off.
    WakesOff,
    /// Waits until other work or another answer ends.
    Busy,
    /// The company's limit of employees working at once.
    CompanyLimit,
    /// A spending limit is reached, or could not be checked.
    Budget,
    /// The AI plan's usage limit is reached.
    UsageLimit,
    /// A token limit applies and the answer's tokens cannot be counted first.
    NoTokenCount,
    /// No connected model can take it now.
    NoModel,
    /// An action waits for a decision on its card.
    Approval,
    /// A question to the owner waits for an answer on its card.
    Question,
    /// The owner has to allow the employee's program to answer in the chat.
    Allow,
    /// The employee's program is not signed in.
    SignIn,
    /// The employee's program is not installed.
    Install,
    /// The program may not answer now (a setting or a missing permission).
    NotAllowed,
    /// A person pressed Stop.
    StoppedByYou,
    /// The app closed while it was being answered.
    AppClosed,
    Failed,
}

impl HoldCause {
    fn as_str(self) -> &'static str {
        match self {
            Self::EmergencyStop => "emergency_stop",
            Self::Paused => "paused",
            Self::CompanyStopped => "company_stopped",
            Self::Left => "left",
            Self::Suspended => "suspended",
            Self::WakesOff => "wakes_off",
            Self::Busy => "busy",
            Self::CompanyLimit => "company_limit",
            Self::Budget => "budget",
            Self::UsageLimit => "usage_limit",
            Self::NoTokenCount => "no_token_count",
            Self::NoModel => "no_model",
            Self::Approval => "approval",
            Self::Question => "question",
            Self::Allow => "allow",
            Self::SignIn => "sign_in",
            Self::Install => "install",
            Self::NotAllowed => "not_allowed",
            Self::StoppedByYou => "stopped_by_you",
            Self::AppClosed => "app_closed",
            Self::Failed => "failed",
        }
    }

    /// What the owner has to do before a message held for this can go out.
    pub fn needs(self) -> Option<ChatNeed> {
        match self {
            Self::Allow => Some(ChatNeed::Allow),
            Self::SignIn => Some(ChatNeed::SignIn),
            Self::Install => Some(ChatNeed::Install),
            _ => None,
        }
    }
}

/// Why, with the app's own words for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Why {
    pub cause: HoldCause,
    pub detail: String,
}

impl Why {
    pub fn new(cause: HoldCause, detail: impl Into<String>) -> Self {
        Self {
            cause,
            detail: detail.into(),
        }
    }
}

/// A person's message not read yet.
#[derive(Debug, Clone)]
pub(super) struct Pending {
    pub message_id: MessageId,
    pub body: String,
    /// The owner or another person: whose conversation it is in.
    pub author: Participant,
    pub sent_by: String,
    /// How the employee is told who writes, when it is not the owner.
    pub sender: Option<String>,
    pub note_id: Option<String>,
}

#[derive(Debug, Clone)]
pub(super) struct ReplyRow {
    pub id: String,
    pub employee_id: EmployeeId,
    /// Whose conversation it answers.
    pub with: Participant,
    pub path: ReplyPath,
    pub task_id: Option<TaskId>,
    pub state: ReplyState,
    pub reason: Option<String>,
    pub message_id: Option<MessageId>,
    pub started_at: DateTime<Utc>,
    pub ended_at: Option<DateTime<Utc>>,
    /// The latest run of its task, as recorded.
    pub run: Option<RunRow>,
    pub task_cancelled: bool,
    pub usage: Option<ReplyUsage>,
}

#[derive(Debug, Clone)]
pub(super) struct RunRow {
    pub id: RunId,
    pub status: AgentStatus,
    pub reason: Option<String>,
    pub model: Option<ModelRef>,
    pub steps: u32,
}

#[derive(Debug, Clone)]
pub(super) struct DeliveryRow {
    pub message_id: MessageId,
    pub state: Delivery,
    pub reason: Option<String>,
    pub cause: Option<HoldCause>,
    pub needs: Option<ChatNeed>,
    pub task_id: Option<TaskId>,
    pub reply_id: Option<String>,
    /// The run that read it, when one did.
    pub read_by: Option<RunId>,
}

#[derive(Clone)]
pub(super) struct ChatStore {
    pool: SqlitePool,
}

/// A message no run has read.
#[derive(Debug, Clone)]
pub(super) struct QueueRow {
    pub message: Pending,
    pub state: Delivery,
    pub reason: Option<String>,
    pub cause: Option<HoldCause>,
    pub reply_id: Option<String>,
}

type Res<T> = CoreResult<T>;

fn db(e: sqlx::Error) -> CoreError {
    StorageError::from(e).into()
}

fn id<T: std::str::FromStr>(what: &str, raw: &str) -> Res<T> {
    raw.parse()
        .map_err(|_| CoreError::Internal(format!("stored {what} {raw:?} is not valid")))
}

fn opt_id<T: std::str::FromStr>(r: &SqliteRow, col: &str) -> Res<Option<T>> {
    r.get::<Option<String>, _>(col)
        .map(|s| id(col, &s))
        .transpose()
}

fn person(raw: &str) -> Res<Participant> {
    Participant::from_key(raw).map_err(CommsError::into)
}

fn tag<T: DeserializeOwned>(raw: &str) -> Res<T> {
    serde_json::from_value(serde_json::Value::String(raw.into()))
        .map_err(|_| CoreError::Internal(format!("stored chat state {raw:?} is not known")))
}

const REPLY: &str = "SELECT p.*, r.id AS run_id, r.status AS run_status,
        json_extract(r.state, '$.status_reason') AS run_reason,
        json_extract(r.state, '$.current_model') AS run_model,
        json_extract(r.state, '$.steps') AS run_steps,
        COALESCE(t.status = 'cancelled', 0) AS task_cancelled
     FROM chat_replies p
     LEFT JOIN tasks t ON t.id = p.task_id
     LEFT JOIN agent_runs r ON r.id =
        (SELECT x.id FROM agent_runs x WHERE x.task_id = p.task_id ORDER BY x.created_at DESC, x.id DESC LIMIT 1)";

fn reply_from(r: &SqliteRow) -> Res<ReplyRow> {
    let run = match opt_id::<RunId>(r, "run_id")? {
        None => None,
        Some(run) => Some(RunRow {
            id: run,
            status: tag(r.get("run_status"))?,
            reason: r.get("run_reason"),
            model: r
                .get::<Option<String>, _>("run_model")
                .map(|m| serde_json::from_str(&m))
                .transpose()
                .map_err(|e| CoreError::Internal(format!("stored run model: {e}")))?,
            steps: r
                .get::<Option<i64>, _>("run_steps")
                .and_then(|n| u32::try_from(n).ok())
                .unwrap_or(0),
        }),
    };
    Ok(ReplyRow {
        id: r.get("id"),
        employee_id: id("employee id", r.get("employee_id"))?,
        with: person(r.get("with_person"))?,
        path: tag(r.get("path"))?,
        task_id: opt_id(r, "task_id")?,
        state: tag(r.get("state"))?,
        reason: r.get("reason"),
        message_id: opt_id(r, "message_id")?,
        started_at: parse_ts(r.get("started_at"))?,
        ended_at: r
            .get::<Option<String>, _>("ended_at")
            .map(|s| parse_ts(&s))
            .transpose()?,
        run,
        task_cancelled: r.get("task_cancelled"),
        usage: usage_from(r),
    })
}

fn usage_from(r: &SqliteRow) -> Option<ReplyUsage> {
    let n = |col: &str| {
        r.get::<Option<i64>, _>(col)
            .and_then(|n| u64::try_from(n).ok())
    };
    // No report yet (or never, for an answer that was cut off): nothing to
    // show, though the launch still counts as one use in the limits.
    let duration_ms = n("duration_ms")?;
    Some(ReplyUsage {
        agent_id: r.get::<Option<String>, _>("agent_id")?,
        input_tokens: n("input_tokens"),
        output_tokens: n("output_tokens"),
        cache_read_tokens: n("cache_read_tokens"),
        cache_write_tokens: n("cache_write_tokens"),
        api_list_price_usd: r.get("reported_cost_usd"),
        duration_ms,
        counted_in_limits: true,
    })
}

/// `n` placeholders for an `IN (...)` list.
fn marks(n: usize) -> String {
    vec!["?"; n].join(",")
}

impl ChatStore {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    // ---- deliveries ------------------------------------------------------

    pub async fn add(
        &self,
        message: MessageId,
        employee: EmployeeId,
        company: CompanyId,
        author: Participant,
        sent_by: &str,
        sender: Option<&str>,
    ) -> Res<()> {
        sqlx::query(
            "INSERT INTO chat_deliveries (message_id, employee_id, company_id, author, sent_by, sender, state, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, 'waiting', ?)",
        )
        .bind(message.to_string())
        .bind(employee.to_string())
        .bind(company.to_string())
        .bind(author.key())
        .bind(sent_by)
        .bind(sender)
        .bind(ts(aai_core::now()))
        .execute(&self.pool)
        .await
        .map_err(db)?;
        Ok(())
    }

    /// Messages to `employee` in `state`, in the order they were sent.
    pub async fn pending(&self, employee: EmployeeId, state: Delivery) -> Res<Vec<Pending>> {
        let rows = sqlx::query(
            "SELECT d.message_id, d.author, d.sent_by, d.sender, d.note_id, m.body
             FROM chat_deliveries d JOIN comms_messages m ON m.id = d.message_id
             WHERE d.employee_id = ? AND d.state = ? AND m.deleted_at IS NULL ORDER BY m.seq",
        )
        .bind(employee.to_string())
        .bind(state.as_str())
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        rows.iter().map(pending_from).collect()
    }

    /// What `author` wrote to `employee` and nobody has read, in order.
    pub async fn queue(&self, employee: EmployeeId, author: Participant) -> Res<Vec<QueueRow>> {
        let rows = sqlx::query(
            "SELECT d.message_id, d.author, d.sent_by, d.sender, d.note_id, d.state, d.reason,
                    d.cause, d.reply_id, m.body
             FROM chat_deliveries d
             JOIN comms_messages m ON m.id = d.message_id AND m.deleted_at IS NULL
             LEFT JOIN owner_notes n ON n.id = d.note_id
             WHERE d.employee_id = ? AND d.author = ?
               AND (d.state IN ('waiting', 'held') OR (d.state = 'in_run' AND n.status = 'queued'))
             ORDER BY m.seq",
        )
        .bind(employee.to_string())
        .bind(author.key())
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        rows.iter()
            .map(|r| {
                Ok(QueueRow {
                    message: pending_from(r)?,
                    state: tag(r.get("state"))?,
                    reason: r.get("reason"),
                    cause: cause_from(r)?,
                    reply_id: r.get("reply_id"),
                })
            })
            .collect()
    }

    /// A removed message has no delivery any more.
    pub async fn forget(&self, message: MessageId) -> Res<()> {
        sqlx::query("DELETE FROM chat_deliveries WHERE message_id = ?")
            .bind(message.to_string())
            .execute(&self.pool)
            .await
            .map_err(db)?;
        Ok(())
    }

    /// Messages handed to `task` as notes that no run has read yet.
    pub async fn unread_in(&self, task: TaskId) -> Res<Vec<Pending>> {
        let rows = sqlx::query(
            "SELECT d.message_id, d.author, d.sent_by, d.sender, d.note_id, m.body
             FROM chat_deliveries d
             JOIN comms_messages m ON m.id = d.message_id
             JOIN owner_notes n ON n.id = d.note_id AND n.status = 'queued'
             WHERE d.task_id = ? AND d.state = 'in_run' ORDER BY m.seq",
        )
        .bind(task.to_string())
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        rows.iter().map(pending_from).collect()
    }

    /// Tasks holding messages no run has read yet.
    pub async fn tasks_with_unread(&self) -> Res<Vec<TaskId>> {
        let rows: Vec<(String,)> = sqlx::query_as(
            "SELECT DISTINCT d.task_id FROM chat_deliveries d
             JOIN owner_notes n ON n.id = d.note_id AND n.status = 'queued'
             WHERE d.state = 'in_run' AND d.task_id IS NOT NULL",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        rows.iter().map(|(t,)| id("task id", t)).collect()
    }

    /// Employees with messages that go out by themselves.
    pub async fn employees_waiting(&self) -> Res<Vec<EmployeeId>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        employees_waiting_in(&mut conn).await
    }

    /// Move messages that are still `from` to a state without a run
    /// (`waiting`, `held`), or keep them there with a new reason. A message
    /// that left `from` since it was read (a stop held it, it was removed)
    /// is left where it went.
    pub async fn put_back(
        &self,
        messages: &[Pending],
        from: Delivery,
        to: Delivery,
        why: Option<&Why>,
    ) -> Res<()> {
        // All or none: a failure part way leaves every message as it was.
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await.map_err(db)?;
        for m in messages {
            sqlx::query(
                "UPDATE chat_deliveries SET state = ?, reason = ?, cause = ?, needs = ?, note_id = NULL,
                        task_id = NULL, reply_id = NULL, updated_at = ? WHERE message_id = ? AND state = ?",
            )
            .bind(to.as_str())
            .bind(why.map(|w| w.detail.as_str()))
            .bind(why.map(|w| w.cause.as_str()))
            .bind(why.and_then(|w| w.cause.needs()).map(ChatNeed::as_str))
            .bind(ts(aai_core::now()))
            .bind(m.message_id.to_string())
            .bind(from.as_str())
            .execute(&mut *tx)
            .await
            .map_err(db)?;
        }
        tx.commit().await.map_err(db)
    }

    /// Hold messages that are still `from` until the owner sends them,
    /// saying why.
    pub async fn hold(&self, messages: &[Pending], from: Delivery, why: &Why) -> Res<()> {
        self.put_back(messages, from, Delivery::Held, Some(why))
            .await
    }

    /// Given to an agent program, which is writing `reply`: all or none. A
    /// message no longer waiting undoes it, as for a hand-over.
    pub async fn answering(&self, messages: &[Pending], reply: &str) -> Res<()> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await.map_err(db)?;
        for m in messages {
            let changed = sqlx::query(
                "UPDATE chat_deliveries SET state = 'answering', reason = NULL, cause = NULL, needs = NULL,
                        note_id = NULL, task_id = NULL, reply_id = ?, updated_at = ?
                 WHERE message_id = ? AND state = 'waiting'",
            )
            .bind(reply)
            .bind(ts(aai_core::now()))
            .bind(m.message_id.to_string())
            .execute(&mut *tx)
            .await
            .map_err(db)?
            .rows_affected();
            if changed != 1 {
                // Dropping `tx` undoes the messages already marked.
                return Err(CoreError::Conflict(MOVED.into()));
            }
        }
        tx.commit().await.map_err(db)
    }

    /// The program has answered what it was given for `reply`.
    pub async fn delivered(&self, reply: &str) -> Res<()> {
        sqlx::query(
            "UPDATE chat_deliveries SET state = 'delivered', reason = NULL, updated_at = ?
             WHERE reply_id = ? AND state = 'answering'",
        )
        .bind(ts(aai_core::now()))
        .bind(reply)
        .execute(&self.pool)
        .await
        .map_err(db)?;
        Ok(())
    }

    /// The app closed while agent programs were writing: their answers have
    /// stopped, and what they were given is held.
    pub async fn close_interrupted(&self, why: &Why) -> Res<()> {
        let now = ts(aai_core::now());
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await.map_err(db)?;
        for sql in [
            "UPDATE chat_replies SET state = 'stopped', reason = ?, ended_at = ?
             WHERE path = 'cli' AND state IN ('working', 'waiting')",
            "UPDATE chat_deliveries SET state = 'held', reason = ?, updated_at = ?,
                    cause = 'app_closed', needs = NULL WHERE state = 'answering'",
        ] {
            sqlx::query(sql)
                .bind(&why.detail)
                .bind(&now)
                .execute(&mut *tx)
                .await
                .map_err(db)?;
        }
        tx.commit().await.map_err(db)
    }

    /// Take a message back from the run it was handed to: its note, if no run
    /// has read it, goes and the message waits again, in one transaction, so a
    /// failure leaves both as they were. `false` when a run read the note.
    pub async fn take_back_note(&self, message: MessageId, note: &str) -> Res<bool> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await.map_err(db)?;
        let back = take_back_in(&mut tx, message, note, Delivery::Waiting, None).await?;
        tx.commit().await.map_err(db)?;
        Ok(back)
    }

    /// [`Self::take_back_note`] for several messages at once, all or none:
    /// each whose note no run has read goes back to `to`. A note read in the
    /// meantime stays read. Returns the messages taken back.
    pub async fn take_back_notes(
        &self,
        messages: &[Pending],
        to: Delivery,
        why: Option<&Why>,
    ) -> Res<Vec<MessageId>> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await.map_err(db)?;
        let mut back = Vec::new();
        for m in messages {
            if let Some(note) = &m.note_id
                && take_back_in(&mut tx, m.message_id, note, to, why).await?
            {
                back.push(m.message_id);
            }
        }
        tx.commit().await.map_err(db)?;
        Ok(back)
    }

    /// The run of `task` waits (for a decision, for a model): its messages
    /// that no run has read say so. One statement, so a message whose note
    /// was taken back meanwhile is left where it went.
    pub async fn still_in_run(
        &self,
        task: TaskId,
        reply: Option<&str>,
        why: Option<&Why>,
    ) -> Res<()> {
        sqlx::query(
            "UPDATE chat_deliveries SET reason = ?, cause = ?, needs = NULL, reply_id = ?, updated_at = ?
             WHERE task_id = ? AND state = 'in_run'
               AND note_id IN (SELECT id FROM owner_notes WHERE status = 'queued')",
        )
        .bind(why.map(|w| w.detail.as_str()))
        .bind(why.map(|w| w.cause.as_str()))
        .bind(reply)
        .bind(ts(aai_core::now()))
        .bind(task.to_string())
        .execute(&self.pool)
        .await
        .map_err(db)?;
        Ok(())
    }

    /// Hand messages to `task` as owner notes, all or none: each note is
    /// written in the same transaction that marks its message as with the
    /// run, so a message is never both waiting and with a run. A message
    /// that no longer waits (a stop held it, it was removed) undoes the whole
    /// hand-over.
    pub async fn hand_over(
        &self,
        notes: &[(MessageId, NewNote)],
        task: TaskId,
        reply: Option<&str>,
        why: Option<&Why>,
    ) -> Res<()> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await.map_err(db)?;
        for (message, new) in notes {
            let note = aai_runtime::add_note_in(&mut tx, new).await?;
            // Dropping `tx` on an error rolls back the notes already written.
            in_run_in(&mut tx, *message, task, &note.id, reply, why).await?;
        }
        tx.commit().await.map_err(db)
    }

    /// Every message that would go out by itself now waits for a person.
    /// Returns the employees whose messages it held, read in the same
    /// transaction, so a message sent meanwhile is either held and its
    /// employee named, or still waiting.
    pub async fn hold_all(&self, why: &Why) -> Res<Vec<EmployeeId>> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await.map_err(db)?;
        let employees = employees_waiting_in(&mut tx).await?;
        sqlx::query(
            "UPDATE chat_deliveries SET state = 'held', reason = ?, cause = ?, needs = ?, updated_at = ?
             WHERE state = 'waiting'",
        )
        .bind(&why.detail)
        .bind(why.cause.as_str())
        .bind(why.cause.needs().map(ChatNeed::as_str))
        .bind(ts(aai_core::now()))
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        tx.commit().await.map_err(db)?;
        Ok(employees)
    }

    /// What became of these messages. Messages sent before this existed, or
    /// by anyone but the owner, have no row.
    pub async fn deliveries(&self, messages: &[MessageId]) -> Res<Vec<DeliveryRow>> {
        if messages.is_empty() {
            return Ok(Vec::new());
        }
        // Only `?` placeholders are formatted in; every value is bound.
        let sql = format!(
            "SELECT d.*, n.delivered_run_id FROM chat_deliveries d
             LEFT JOIN owner_notes n ON n.id = d.note_id AND n.status = 'delivered'
             WHERE d.message_id IN ({})",
            marks(messages.len())
        );
        let mut q = sqlx::query(sqlx::AssertSqlSafe(sql));
        for m in messages {
            q = q.bind(m.to_string());
        }
        let rows = q.fetch_all(&self.pool).await.map_err(db)?;
        rows.iter()
            .map(|r| {
                Ok(DeliveryRow {
                    message_id: id("message id", r.get("message_id"))?,
                    state: tag(r.get("state"))?,
                    reason: r.get("reason"),
                    cause: cause_from(r)?,
                    needs: r
                        .get::<Option<String>, _>("needs")
                        .map(|n| tag(&n))
                        .transpose()?,
                    task_id: opt_id(r, "task_id")?,
                    reply_id: r.get("reply_id"),
                    read_by: opt_id(r, "delivered_run_id")?,
                })
            })
            .collect()
    }

    // ---- replies ---------------------------------------------------------

    pub async fn add_reply(
        &self,
        employee: EmployeeId,
        company: CompanyId,
        with: Participant,
        path: ReplyPath,
        task: Option<TaskId>,
    ) -> Res<String> {
        let reply = aai_core::id::EventId::new().to_string();
        sqlx::query(
            "INSERT INTO chat_replies (id, employee_id, company_id, with_person, path, task_id, state, started_at)
             VALUES (?, ?, ?, ?, ?, ?, 'working', ?)",
        )
        .bind(&reply)
        .bind(employee.to_string())
        .bind(company.to_string())
        .bind(with.key())
        .bind(match path {
            ReplyPath::Engine => "engine",
            ReplyPath::Cli => "cli",
        })
        .bind(task.map(|t| t.to_string()))
        .bind(ts(aai_core::now()))
        .execute(&self.pool)
        .await
        .map_err(db)?;
        Ok(reply)
    }

    /// The program is about to start for `reply`: from now on the answer
    /// counts as one use of unknown size, until its report replaces that
    /// ([`Self::add_usage`]). Nothing else changes.
    pub async fn mark_launched(&self, reply: &str, agent_id: &str) -> Res<()> {
        sqlx::query("UPDATE chat_replies SET agent_id = ? WHERE id = ? AND path = 'cli'")
            .bind(agent_id)
            .bind(reply)
            .execute(&self.pool)
            .await
            .map_err(db)?;
        Ok(())
    }

    /// The program never started for `reply` after all (refused, busy, not
    /// installed): it used nothing.
    pub async fn unmark_launched(&self, reply: &str) -> Res<()> {
        sqlx::query(
            "UPDATE chat_replies SET agent_id = NULL WHERE id = ? AND input_tokens IS NULL
                AND output_tokens IS NULL AND duration_ms IS NULL",
        )
        .bind(reply)
        .execute(&self.pool)
        .await
        .map_err(db)?;
        Ok(())
    }

    pub async fn add_usage(&self, reply: &str, u: &ReplyUsage) -> Res<()> {
        let n = |v: Option<u64>| v.map(|v| i64::try_from(v).unwrap_or(i64::MAX));
        sqlx::query(
            "UPDATE chat_replies SET agent_id = ?, input_tokens = ?, output_tokens = ?, cache_read_tokens = ?,
                    cache_write_tokens = ?, reported_cost_usd = ?, duration_ms = ? WHERE id = ?",
        )
        .bind(&u.agent_id)
        .bind(n(u.input_tokens))
        .bind(n(u.output_tokens))
        .bind(n(u.cache_read_tokens))
        .bind(n(u.cache_write_tokens))
        .bind(u.api_list_price_usd)
        .bind(n(Some(u.duration_ms)))
        .bind(reply)
        .execute(&self.pool)
        .await
        .map_err(db)?;
        Ok(())
    }

    /// The messages a reply was given.
    pub async fn messages_of(&self, reply: &str) -> Res<Vec<MessageId>> {
        let rows: Vec<(String,)> =
            sqlx::query_as("SELECT message_id FROM chat_deliveries WHERE reply_id = ?")
                .bind(reply)
                .fetch_all(&self.pool)
                .await
                .map_err(db)?;
        rows.iter().map(|(m,)| id("message id", m)).collect()
    }

    /// A reply that never started: as if it had not been tried.
    pub async fn drop_reply(&self, reply: &str) -> Res<()> {
        sqlx::query("DELETE FROM chat_replies WHERE id = ?")
            .bind(reply)
            .execute(&self.pool)
            .await
            .map_err(db)?;
        Ok(())
    }

    pub async fn set_reply(
        &self,
        reply: &str,
        state: ReplyState,
        reason: Option<&str>,
        message: Option<MessageId>,
    ) -> Res<()> {
        let now = ts(aai_core::now());
        sqlx::query(
            "UPDATE chat_replies SET state = ?, reason = ?, message_id = COALESCE(?, message_id),
                    ended_at = ? WHERE id = ?",
        )
        .bind(state.as_str())
        .bind(reason)
        .bind(message.map(|m| m.to_string()))
        .bind((!state.is_open()).then_some(now))
        .bind(reply)
        .execute(&self.pool)
        .await
        .map_err(db)?;
        Ok(())
    }

    pub async fn reply_of_task(&self, task: TaskId) -> Res<Option<ReplyRow>> {
        self.one_reply(format!("{REPLY} WHERE p.task_id = ?"), &[task.to_string()])
            .await
    }

    /// The employee's newest reply to `with` that has not ended.
    pub async fn open_reply(
        &self,
        employee: EmployeeId,
        with: Participant,
    ) -> Res<Option<ReplyRow>> {
        self.one_reply(
            format!(
                "{REPLY} WHERE p.employee_id = ? AND p.with_person = ? AND p.state IN ('working', 'waiting')
                 ORDER BY p.started_at DESC, p.id DESC LIMIT 1"
            ),
            &[employee.to_string(), with.key()],
        )
        .await
    }

    async fn one_reply(&self, sql: String, binds: &[String]) -> Res<Option<ReplyRow>> {
        let mut q = sqlx::query(sqlx::AssertSqlSafe(sql));
        for b in binds {
            q = q.bind(b);
        }
        let row = q.fetch_optional(&self.pool).await.map_err(db)?;
        row.as_ref().map(reply_from).transpose()
    }

    /// The replies these messages led to or hold, and the employee's open ones.
    pub async fn replies(
        &self,
        employee: EmployeeId,
        with: Participant,
        messages: &[MessageId],
    ) -> Res<Vec<ReplyRow>> {
        let m = marks(messages.len());
        let sql = format!(
            "{REPLY} WHERE p.employee_id = ? AND p.with_person = ? AND (p.state IN ('working', 'waiting') OR p.message_id IN ({m})
                OR p.id IN (SELECT reply_id FROM chat_deliveries WHERE message_id IN ({m})))
             ORDER BY p.started_at, p.id"
        );
        let mut q = sqlx::query(sqlx::AssertSqlSafe(sql))
            .bind(employee.to_string())
            .bind(with.key());
        for _ in 0..2 {
            for id in messages {
                q = q.bind(id.to_string());
            }
        }
        let rows = q.fetch_all(&self.pool).await.map_err(db)?;
        rows.iter().map(reply_from).collect()
    }

    /// Tool calls per run and tool: (run, tool, calls, not succeeded).
    pub async fn tool_counts(&self, runs: &[RunId]) -> Res<Vec<(RunId, String, u32, u32)>> {
        if runs.is_empty() {
            return Ok(Vec::new());
        }
        let sql = format!(
            "SELECT run_id, tool, COUNT(*) AS calls,
                    SUM(status IN ('failed', 'uncertain')) AS failed
             FROM tool_executions WHERE run_id IN ({}) GROUP BY run_id, tool ORDER BY MIN(started_at)",
            marks(runs.len())
        );
        let mut q = sqlx::query(sqlx::AssertSqlSafe(sql));
        for r in runs {
            q = q.bind(r.to_string());
        }
        let rows = q.fetch_all(&self.pool).await.map_err(db)?;
        let n = |v: i64| u32::try_from(v).unwrap_or(u32::MAX);
        rows.iter()
            .map(|r| {
                Ok((
                    id("run id", r.get("run_id"))?,
                    r.get("tool"),
                    n(r.get("calls")),
                    n(r.get("failed")),
                ))
            })
            .collect()
    }
}

fn cause_from(r: &SqliteRow) -> Res<Option<HoldCause>> {
    r.get::<Option<String>, _>("cause")
        .map(|c| tag(&c))
        .transpose()
}

fn pending_from(r: &SqliteRow) -> Res<Pending> {
    Ok(Pending {
        message_id: id("message id", r.get("message_id"))?,
        body: r.get("body"),
        author: person(r.get("author"))?,
        sent_by: r.get("sent_by"),
        sender: r.get("sender"),
        note_id: r.get("note_id"),
    })
}

/// Employees with messages that go out by themselves, on `conn`.
async fn employees_waiting_in(conn: &mut sqlx::SqliteConnection) -> Res<Vec<EmployeeId>> {
    let rows: Vec<(String,)> = sqlx::query_as(
        "SELECT d.employee_id FROM chat_deliveries d
         JOIN comms_messages m ON m.id = d.message_id AND m.deleted_at IS NULL
         WHERE d.state = 'waiting' GROUP BY d.employee_id ORDER BY MIN(m.seq)",
    )
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?;
    rows.iter().map(|(e,)| id("employee id", e)).collect()
}

/// One take-back inside a transaction: the note goes only if no run has read
/// it, and then its message is set to `to`.
async fn take_back_in(
    tx: &mut sqlx::SqliteConnection,
    message: MessageId,
    note: &str,
    to: Delivery,
    why: Option<&Why>,
) -> Res<bool> {
    let gone = sqlx::query("DELETE FROM owner_notes WHERE id = ? AND status = 'queued'")
        .bind(note)
        .execute(&mut *tx)
        .await
        .map_err(db)?
        .rows_affected();
    if gone == 0 {
        return Ok(false);
    }
    sqlx::query(
        "UPDATE chat_deliveries SET state = ?, reason = ?, cause = ?, needs = ?, note_id = NULL,
                task_id = NULL, reply_id = NULL, updated_at = ? WHERE message_id = ? AND note_id = ?",
    )
    .bind(to.as_str())
    .bind(why.map(|w| w.detail.as_str()))
    .bind(why.map(|w| w.cause.as_str()))
    .bind(why.and_then(|w| w.cause.needs()).map(ChatNeed::as_str))
    .bind(ts(aai_core::now()))
    .bind(message.to_string())
    .bind(note)
    .execute(&mut *tx)
    .await
    .map_err(db)?;
    Ok(true)
}

const MOVED: &str = "a message changed while it was being sent on; it stays as it is";

/// A hand-over found a message no longer waiting, and nothing was handed.
pub(super) fn moved(e: &CoreError) -> bool {
    matches!(e, CoreError::Conflict(m) if m == MOVED)
}

/// Mark a waiting message as handed to `task` as `note`, inside the caller's
/// transaction. A conflict when it was not waiting any more.
async fn in_run_in(
    conn: &mut sqlx::SqliteConnection,
    message: MessageId,
    task: TaskId,
    note: &str,
    reply: Option<&str>,
    why: Option<&Why>,
) -> Res<()> {
    let changed = sqlx::query(
        "UPDATE chat_deliveries SET state = 'in_run', reason = ?, cause = ?, needs = NULL, note_id = ?,
                task_id = ?, reply_id = ?, updated_at = ? WHERE message_id = ? AND state = 'waiting'",
    )
    .bind(why.map(|w| w.detail.as_str()))
    .bind(why.map(|w| w.cause.as_str()))
    .bind(note)
    .bind(task.to_string())
    .bind(reply)
    .bind(ts(aai_core::now()))
    .bind(message.to_string())
    .execute(&mut *conn)
    .await
    .map_err(db)?
    .rows_affected();
    if changed != 1 {
        return Err(CoreError::Conflict(MOVED.into()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn state(pool: &SqlitePool, m: MessageId) -> String {
        sqlx::query_scalar("SELECT state FROM chat_deliveries WHERE message_id = ?")
            .bind(m.to_string())
            .fetch_one(pool)
            .await
            .unwrap()
    }

    /// Putting messages back is all or none: when one of them cannot be
    /// moved, none is.
    #[tokio::test]
    async fn putting_messages_back_is_all_or_none() {
        let db = aai_storage::Db::open_in_memory().await.unwrap();
        let pool = db.pool().clone();
        // Rows of their own, without the messages and people around them.
        sqlx::query("PRAGMA foreign_keys = OFF")
            .execute(&pool)
            .await
            .unwrap();
        let store = ChatStore::new(pool.clone());
        let mut messages = Vec::new();
        for _ in 0..2 {
            let m = MessageId::new();
            store
                .add(
                    m,
                    EmployeeId::new(),
                    CompanyId::new(),
                    Participant::Owner,
                    "owner",
                    None,
                )
                .await
                .unwrap();
            messages.push(Pending {
                message_id: m,
                body: String::new(),
                author: Participant::Owner,
                sent_by: "owner".into(),
                sender: None,
                note_id: None,
            });
        }
        // The second cannot change.
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "CREATE TRIGGER refuse BEFORE UPDATE ON chat_deliveries
             WHEN OLD.message_id = '{}' BEGIN SELECT RAISE(ABORT, 'refused'); END",
            messages[1].message_id
        )))
        .execute(&pool)
        .await
        .unwrap();
        let why = Why::new(HoldCause::Paused, "paused");
        assert!(
            store
                .hold(&messages, Delivery::Waiting, &why)
                .await
                .is_err()
        );
        assert_eq!(state(&pool, messages[0].message_id).await, "waiting");
        assert_eq!(state(&pool, messages[1].message_id).await, "waiting");
    }
}
