//! Spend check-ins: a task stops and asks the owner once when its own spend
//! passes an amount the owner set for the company. Off until it is set.
//!
//! The question is decided here, before the model call, next to the caps.
//! Until the owner says "keep going" the task makes no unattended model call.
//! Spend is what `model_usage` recorded for the task, over its whole life. A
//! request without a recorded cost cannot be counted: it is reported next to
//! the known figure, and a task whose every request is unpriced never asks.

use crate::admin::audit;
use crate::authority::{Effect, authorize};
use crate::error::{BudgetError, BudgetResult};
use crate::gate::BudgetGate;
use crate::model::{AuditData, BlockReason, Scope};
use crate::money::{Money, format_micros};
use crate::spend;
use crate::store::{check_scope, parse_id};
use aai_core::id::{CompanyId, TaskId};
use aai_security::Actor;
use aai_storage::{parse_ts, ts};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::sqlite::SqliteRow;
use sqlx::{Row, SqliteConnection};

/// The owner's answer to a check-in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckInAnswer {
    /// The task goes on and is not asked again (the caps still apply).
    KeepGoing,
    /// The task stays stopped until somebody answers "keep going".
    KeepPaused,
}

impl CheckInAnswer {
    fn as_str(self) -> &'static str {
        match self {
            Self::KeepGoing => "keep_going",
            Self::KeepPaused => "keep_paused",
        }
    }
    fn parse(s: &str) -> BudgetResult<Self> {
        match s {
            "keep_going" => Ok(Self::KeepGoing),
            "keep_paused" => Ok(Self::KeepPaused),
            o => Err(BudgetError::Corrupt(format!(
                "unknown check-in answer {o:?}"
            ))),
        }
    }
}

/// A question a task asked about its spend.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpendCheckIn {
    pub task: TaskId,
    pub task_title: String,
    pub company: CompanyId,
    /// The owner's amount when the task asked.
    pub amount_micros: i64,
    /// Known spend when the task asked: a lower bound if `unpriced_requests > 0`.
    pub spent_micros: i64,
    pub unpriced_requests: u64,
    pub asked_at: DateTime<Utc>,
    /// `None` while the task waits for an answer.
    pub answer: Option<CheckInAnswer>,
    pub answered_by: Option<String>,
    pub answered_at: Option<DateTime<Utc>>,
}

/// An answered check-in and its audit entry.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CheckInAnswered {
    pub check_in: SpendCheckIn,
    pub audit: AuditData,
}

macro_rules! check_in_rows {
    ($rest:literal) => {
        concat!(
            "SELECT c.task_id, t.title, c.company_id, c.amount_micros, c.spent_micros,
                    c.unpriced_requests, c.asked_at, c.answer, c.answered_by, c.answered_at
             FROM spend_check_ins c JOIN tasks t ON t.id = c.task_id ",
            $rest
        )
    };
}

const ONE: &str = check_in_rows!("WHERE c.task_id = ?");
/// Questions that hold a task back now. A finished or cancelled task has
/// nothing left to hold.
const HOLDING: &str = check_in_rows!(
    "WHERE c.company_id = ? AND (c.answer IS NULL OR c.answer = 'keep_paused')
       AND t.status NOT IN ('completed', 'cancelled')
     ORDER BY c.answer IS NOT NULL, c.asked_at, c.task_id"
);

/// Whether `task` must wait for the owner, recording the question the first
/// time. `None`: go on.
pub(crate) async fn hold(
    conn: &mut SqliteConnection,
    task: TaskId,
    now: DateTime<Utc>,
) -> BudgetResult<Option<BlockReason>> {
    if let Some(c) = get(conn, task).await? {
        return Ok(match c.answer {
            Some(CheckInAnswer::KeepGoing) => None,
            _ => Some(reason(&c, false)),
        });
    }
    // The task's own company decides, whoever works on it.
    let row: Option<(String, i64)> = sqlx::query_as(
        "SELECT t.company_id, s.amount_micros FROM tasks t
         JOIN spend_check_in_settings s ON s.company_id = t.company_id WHERE t.id = ?",
    )
    .bind(task.to_string())
    .fetch_optional(&mut *conn)
    .await?;
    let Some((company, amount)) = row else {
        return Ok(None);
    };
    let spent = spend::recorded_for_task(conn, task).await?;
    if spent.cost_micros < amount {
        return Ok(None);
    }
    let unpriced = i64::try_from(spent.unpriced)
        .map_err(|_| BudgetError::Corrupt("request count out of range".into()))?;
    let asked = sqlx::query(
        "INSERT INTO spend_check_ins
            (task_id, company_id, amount_micros, spent_micros, unpriced_requests, asked_at)
         VALUES (?, ?, ?, ?, ?, ?) ON CONFLICT(task_id) DO NOTHING",
    )
    .bind(task.to_string())
    .bind(company)
    .bind(amount)
    .bind(spent.cost_micros)
    .bind(unpriced)
    .bind(ts(now))
    .execute(&mut *conn)
    .await?
    .rows_affected()
        == 1;
    // Two calls of one task can get here together: one asks, both wait.
    Ok(match get(conn, task).await? {
        Some(c) if c.answer != Some(CheckInAnswer::KeepGoing) => Some(reason(&c, asked)),
        _ => None,
    })
}

fn reason(c: &SpendCheckIn, newly_asked: bool) -> BlockReason {
    BlockReason::SpendCheckIn {
        task: c.task,
        amount_micros: c.amount_micros,
        spent_micros: c.spent_micros,
        unpriced_requests: c.unpriced_requests,
        kept_paused: c.answer == Some(CheckInAnswer::KeepPaused),
        newly_asked,
    }
}

async fn get(conn: &mut SqliteConnection, task: TaskId) -> BudgetResult<Option<SpendCheckIn>> {
    let row = sqlx::query(ONE)
        .bind(task.to_string())
        .fetch_optional(&mut *conn)
        .await?;
    row.as_ref().map(from_row).transpose()
}

async fn amount(conn: &mut SqliteConnection, company: CompanyId) -> BudgetResult<Option<i64>> {
    Ok(
        sqlx::query_scalar(
            "SELECT amount_micros FROM spend_check_in_settings WHERE company_id = ?",
        )
        .bind(company.to_string())
        .fetch_optional(&mut *conn)
        .await?,
    )
}

fn from_row(r: &SqliteRow) -> BudgetResult<SpendCheckIn> {
    let unpriced: i64 = r.try_get("unpriced_requests")?;
    Ok(SpendCheckIn {
        task: parse_id("task id", &r.try_get::<String, _>("task_id")?)?,
        task_title: r.try_get("title")?,
        company: parse_id("company id", &r.try_get::<String, _>("company_id")?)?,
        amount_micros: r.try_get("amount_micros")?,
        spent_micros: r.try_get("spent_micros")?,
        unpriced_requests: u64::try_from(unpriced)
            .map_err(|_| BudgetError::Corrupt(format!("negative request count {unpriced}")))?,
        asked_at: parse_ts(&r.try_get::<String, _>("asked_at")?)?,
        answer: r
            .try_get::<Option<String>, _>("answer")?
            .as_deref()
            .map(CheckInAnswer::parse)
            .transpose()?,
        answered_by: r.try_get("answered_by")?,
        answered_at: r
            .try_get::<Option<String>, _>("answered_at")?
            .as_deref()
            .map(parse_ts)
            .transpose()?,
    })
}

impl BudgetGate {
    /// The amount, in micros, at which a task of the company asks. `None`: off.
    pub async fn check_in_amount(&self, company: CompanyId) -> BudgetResult<Option<i64>> {
        let mut conn = self.pool.acquire().await?;
        amount(&mut conn, company).await
    }

    /// Set the amount at which each task asks once, or turn check-ins off.
    /// Turning them on or lowering the amount needs a manager; raising it or
    /// turning them off lets more be spent and needs the owner.
    ///
    /// Unanswered questions the new amount would not have asked are withdrawn.
    /// A task the owner chose to keep paused stays paused.
    pub async fn set_check_in_amount(
        &self,
        company: CompanyId,
        limit: Option<Money>,
        actor: &Actor,
    ) -> BudgetResult<AuditData> {
        let mut approver = authorize(actor, company, Effect::Tightens)?;
        let new = limit.as_ref().map(Money::to_micros).transpose()?;
        if new == Some(0) {
            return Err(BudgetError::Invalid(
                "the check-in amount must be more than zero".into(),
            ));
        }
        let now = self.now();
        let scope = Scope::company(company);
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        check_scope(&mut tx, &scope).await?;
        let before = amount(&mut tx, company).await?;
        let loosens = match (before, new) {
            (None, _) => false,
            (Some(_), None) => true,
            (Some(b), Some(n)) => n > b,
        };
        if loosens {
            approver = authorize(actor, company, Effect::Loosens)?;
        }
        match new {
            Some(n) => {
                sqlx::query(
                    "INSERT INTO spend_check_in_settings (company_id, amount_micros, updated_at, updated_by)
                     VALUES (?, ?, ?, ?)
                     ON CONFLICT(company_id) DO UPDATE SET amount_micros = excluded.amount_micros,
                         updated_at = excluded.updated_at, updated_by = excluded.updated_by",
                )
                .bind(company.to_string())
                .bind(n)
                .bind(ts(now))
                .bind(&approver.user_id)
                .execute(&mut *tx)
                .await?;
            }
            None => {
                sqlx::query("DELETE FROM spend_check_in_settings WHERE company_id = ?")
                    .bind(company.to_string())
                    .execute(&mut *tx)
                    .await?;
            }
        }
        let withdrawn = sqlx::query(
            "DELETE FROM spend_check_ins
             WHERE company_id = ?1 AND answer IS NULL AND (?2 IS NULL OR spent_micros < ?2)",
        )
        .bind(company.to_string())
        .bind(new)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        tx.commit().await?;
        Ok(audit(
            "budget.check_in.set",
            "company",
            company.to_string(),
            &scope,
            &approver,
            now,
            match new {
                Some(n) => format!("Each task asks once when it passes {}", format_micros(n)),
                None => "Turned off spend check-ins".to_string(),
            },
            json!({ "amount_micros": new, "previous_micros": before, "withdrawn_questions": withdrawn }),
        ))
    }

    /// The company's tasks that wait on a check-in: unanswered first, then the
    /// ones kept paused; longest waiting first.
    pub async fn check_ins(&self, company: CompanyId) -> BudgetResult<Vec<SpendCheckIn>> {
        let mut conn = self.pool.acquire().await?;
        let rows = sqlx::query(HOLDING)
            .bind(company.to_string())
            .fetch_all(&mut *conn)
            .await?;
        rows.iter().map(from_row).collect()
    }

    /// Answer a task's check-in. Keep going is owner only (it lets more be
    /// spent); keep paused needs a manager. A task kept paused can be let go
    /// on later; keep going is final, so a task is never asked twice.
    pub async fn answer_check_in(
        &self,
        task: TaskId,
        answer: CheckInAnswer,
        actor: &Actor,
    ) -> BudgetResult<CheckInAnswered> {
        let now = self.now();
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let before = get(&mut tx, task)
            .await?
            .ok_or_else(|| BudgetError::not_found("spend check-in", task))?;
        let effect = match answer {
            CheckInAnswer::KeepGoing => Effect::Loosens,
            CheckInAnswer::KeepPaused => Effect::Tightens,
        };
        let approver = authorize(actor, before.company, effect)?;
        if before.answer == Some(CheckInAnswer::KeepGoing) || before.answer == Some(answer) {
            return Err(BudgetError::Conflict(
                "this spend check-in is already answered".into(),
            ));
        }
        sqlx::query(
            "UPDATE spend_check_ins SET answer = ?, answered_by = ?, answered_at = ? WHERE task_id = ?",
        )
        .bind(answer.as_str())
        .bind(&approver.user_id)
        .bind(ts(now))
        .bind(task.to_string())
        .execute(&mut *tx)
        .await?;
        let check_in = get(&mut tx, task)
            .await?
            .ok_or_else(|| BudgetError::not_found("spend check-in", task))?;
        tx.commit().await?;
        let audit = audit(
            "budget.check_in.answer",
            "task",
            task.to_string(),
            &Scope::company(check_in.company),
            &approver,
            now,
            match answer {
                CheckInAnswer::KeepGoing => "Let the task go on past its spend check-in",
                CheckInAnswer::KeepPaused => "Kept the task paused at its spend check-in",
            }
            .to_string(),
            json!({
                "answer": answer, "previous_answer": before.answer,
                "amount_micros": check_in.amount_micros, "spent_micros": check_in.spent_micros,
                "unpriced_requests": check_in.unpriced_requests,
            }),
        );
        Ok(CheckInAnswered { check_in, audit })
    }
}
