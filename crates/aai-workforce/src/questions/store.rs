//! Employees' questions (migration `0087_employee_questions.sql`).

use aai_core::id::{CompanyId, EmployeeId, EventId, RunId, TaskId};
use aai_core::{CoreError, CoreResult};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::sqlite::SqliteRow;
use sqlx::{Row, SqlitePool};

/// Longest answer in the owner's own words, in characters.
pub const MAX_ANSWER_CHARS: usize = 4000;
/// Questions one run may ask in all. A run that needs more should hand in
/// what it has and say what is unclear.
const MAX_PER_RUN: i64 = 10;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuestionChoice {
    pub label: String,
    #[serde(default)]
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QuestionStatus {
    Open,
    Answered,
    /// The owner told the employee to decide.
    LeftToEmployee,
}

/// A question to store. Who asks comes from the run, not from the model.
#[derive(Debug, Clone)]
pub struct NewQuestion {
    pub company_id: CompanyId,
    pub employee_id: EmployeeId,
    pub task_id: TaskId,
    pub run_id: RunId,
    pub question: String,
    pub details: Option<String>,
    pub choices: Vec<QuestionChoice>,
    /// Index into `choices`.
    pub recommended: usize,
    pub recommended_reason: String,
}

impl NewQuestion {
    /// Two to five different choices, one of them recommended.
    pub(super) fn check(&self) -> Result<(), String> {
        if !(2..=5).contains(&self.choices.len()) {
            return Err("give between 2 and 5 choices".into());
        }
        if self.recommended >= self.choices.len() {
            return Err("the recommended choice is not one of the choices".into());
        }
        for (i, c) in self.choices.iter().enumerate() {
            let same = |o: &QuestionChoice| o.label.to_lowercase() == c.label.to_lowercase();
            if self.choices[..i].iter().any(same) {
                return Err(format!("the choice \"{}\" is there twice", c.label));
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EmployeeQuestion {
    pub id: String,
    pub company_id: CompanyId,
    pub employee_id: EmployeeId,
    pub task_id: TaskId,
    pub run_id: RunId,
    pub question: String,
    pub details: Option<String>,
    pub choices: Vec<QuestionChoice>,
    /// Index into `choices`.
    pub recommended: usize,
    pub recommended_reason: String,
    pub asked_at: DateTime<Utc>,
    pub status: QuestionStatus,
    pub answer_choice: Option<usize>,
    pub answer_text: Option<String>,
    pub answered_by: Option<String>,
    pub answered_at: Option<DateTime<Utc>>,
}

/// What the owner answers.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum QuestionAnswer {
    /// One of the choices, with the owner's own words if any.
    Choice {
        index: usize,
        #[serde(default)]
        text: Option<String>,
    },
    /// The owner's own words only.
    Text { text: String },
    /// "You decide."
    LeaveToEmployee,
}

/// Whether an answer was applied.
#[derive(Debug, Clone, PartialEq)]
pub enum AnswerOutcome {
    Recorded(Box<EmployeeQuestion>),
    /// Answered before, or the work it was about has ended.
    NotOpen,
}

#[derive(Debug, Clone)]
pub struct QuestionStore {
    pool: SqlitePool,
}

fn internal(e: impl std::fmt::Display) -> CoreError {
    CoreError::Internal(format!("question store: {e}"))
}

const SELECT: &str = "SELECT * FROM employee_questions WHERE id = ?";
/// A question is open while its run can still read the answer.
const OPEN: &str = "SELECT q.* FROM employee_questions q JOIN agent_runs r ON r.id = q.run_id \
     WHERE q.status = 'open' AND r.status NOT IN ('completed', 'failed') \
       AND NOT EXISTS (SELECT 1 FROM tasks t WHERE t.id = q.task_id AND t.status IN ('completed', 'cancelled', 'failed')) \
     ORDER BY q.asked_at, q.id";

impl QuestionStore {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    /// Store a question. When the run already has the same question open
    /// (the call was repeated after an interruption) that one is returned;
    /// another open question is a conflict.
    pub async fn ask(&self, new: NewQuestion) -> CoreResult<EmployeeQuestion> {
        new.check().map_err(CoreError::Invalid)?;
        if let Some(open) = self.open_for_run(new.run_id).await? {
            if open.question == new.question && open.choices == new.choices {
                return Ok(open);
            }
            return Err(CoreError::Conflict(
                "you are already waiting for an answer to another question".into(),
            ));
        }
        let asked: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM employee_questions WHERE run_id = ?")
                .bind(new.run_id.to_string())
                .fetch_one(&self.pool)
                .await
                .map_err(internal)?;
        if asked >= MAX_PER_RUN {
            return Err(CoreError::Conflict(format!(
                "you have already asked {MAX_PER_RUN} questions in this run; decide with what you know, or hand in \
                 what you have and say what is unclear"
            )));
        }
        let id = EventId::new().to_string();
        sqlx::query(
            "INSERT INTO employee_questions (id, company_id, employee_id, task_id, run_id, question, details,
                                             choices, recommended, recommended_reason, asked_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&id)
        .bind(new.company_id.to_string())
        .bind(new.employee_id.to_string())
        .bind(new.task_id.to_string())
        .bind(new.run_id.to_string())
        .bind(&new.question)
        .bind(&new.details)
        .bind(serde_json::to_string(&new.choices).map_err(internal)?)
        .bind(i64::try_from(new.recommended).map_err(internal)?)
        .bind(&new.recommended_reason)
        .bind(aai_storage::ts(aai_core::now()))
        .execute(&self.pool)
        .await
        .map_err(internal)?;
        self.get(&id)
            .await?
            .ok_or_else(|| internal("the question was not stored"))
    }

    pub async fn get(&self, id: &str) -> CoreResult<Option<EmployeeQuestion>> {
        sqlx::query(SELECT)
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(internal)?
            .as_ref()
            .map(from_row)
            .transpose()
    }

    /// The question the run waits for, if any.
    pub async fn open_for_run(&self, run: RunId) -> CoreResult<Option<EmployeeQuestion>> {
        sqlx::query("SELECT * FROM employee_questions WHERE run_id = ? AND status = 'open'")
            .bind(run.to_string())
            .fetch_optional(&self.pool)
            .await
            .map_err(internal)?
            .as_ref()
            .map(from_row)
            .transpose()
    }

    /// Every question that still waits for an answer, longest wait first.
    /// One whose run or task has ended is left out: nobody would read it.
    pub async fn open(&self) -> CoreResult<Vec<EmployeeQuestion>> {
        sqlx::query(OPEN)
            .fetch_all(&self.pool)
            .await
            .map_err(internal)?
            .iter()
            .map(from_row)
            .collect()
    }

    /// Record the answer of `by` (a verified person, as `user:<id>`). Only an
    /// open question of a run that has not ended takes one, and only once.
    pub async fn answer(
        &self,
        id: &str,
        answer: &QuestionAnswer,
        by: &str,
    ) -> CoreResult<AnswerOutcome> {
        let q = self
            .get(id)
            .await?
            .ok_or_else(|| CoreError::not_found("question", id))?;
        let (status, choice, text) = match answer {
            QuestionAnswer::LeaveToEmployee => ("left_to_employee", None, None),
            QuestionAnswer::Text { text } => {
                let text = words(Some(text))?.ok_or_else(|| {
                    CoreError::Invalid("write an answer, or pick a choice".into())
                })?;
                ("answered", None, Some(text))
            }
            QuestionAnswer::Choice { index, text } => {
                if *index >= q.choices.len() {
                    return Err(CoreError::Invalid(
                        "that is not one of the question's choices".into(),
                    ));
                }
                ("answered", Some(*index), words(text.as_deref())?)
            }
        };
        let changed = sqlx::query(
            "UPDATE employee_questions
                SET status = ?, answer_choice = ?, answer_text = ?, answered_by = ?, answered_at = ?
              WHERE id = ? AND status = 'open'
                AND EXISTS (SELECT 1 FROM agent_runs r WHERE r.id = run_id AND r.status NOT IN ('completed', 'failed'))",
        )
        .bind(status)
        .bind(choice.map(i64::try_from).transpose().map_err(internal)?)
        .bind(text)
        .bind(by)
        .bind(aai_storage::ts(aai_core::now()))
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(internal)?
        .rows_affected();
        if changed == 0 {
            return Ok(AnswerOutcome::NotOpen);
        }
        let stored = self
            .get(id)
            .await?
            .ok_or_else(|| CoreError::not_found("question", id))?;
        Ok(AnswerOutcome::Recorded(Box::new(stored)))
    }
}

/// The owner's words, trimmed; `None` when there are none.
fn words(text: Option<&str>) -> CoreResult<Option<String>> {
    let text = text.map(str::trim).filter(|t| !t.is_empty());
    if text.is_some_and(|t| t.chars().count() > MAX_ANSWER_CHARS) {
        return Err(CoreError::Invalid(format!(
            "the answer is longer than {MAX_ANSWER_CHARS} characters"
        )));
    }
    Ok(text.map(str::to_string))
}

fn from_row(r: &SqliteRow) -> CoreResult<EmployeeQuestion> {
    fn id<T: std::str::FromStr>(r: &SqliteRow, col: &str) -> CoreResult<T> {
        let s: String = r.try_get(col).map_err(internal)?;
        s.parse().map_err(|_| internal(format!("bad {col} {s}")))
    }
    fn at(s: &str) -> CoreResult<DateTime<Utc>> {
        Ok(DateTime::parse_from_rfc3339(s)
            .map_err(internal)?
            .with_timezone(&Utc))
    }
    let choices: String = r.try_get("choices").map_err(internal)?;
    let asked: String = r.try_get("asked_at").map_err(internal)?;
    let status: String = r.try_get("status").map_err(internal)?;
    let recommended: i64 = r.try_get("recommended").map_err(internal)?;
    let answer_choice: Option<i64> = r.try_get("answer_choice").map_err(internal)?;
    let answered_at: Option<String> = r.try_get("answered_at").map_err(internal)?;
    Ok(EmployeeQuestion {
        id: r.try_get("id").map_err(internal)?,
        company_id: id(r, "company_id")?,
        employee_id: id(r, "employee_id")?,
        task_id: id(r, "task_id")?,
        run_id: id(r, "run_id")?,
        question: r.try_get("question").map_err(internal)?,
        details: r.try_get("details").map_err(internal)?,
        choices: serde_json::from_str(&choices).map_err(internal)?,
        recommended: usize::try_from(recommended).map_err(internal)?,
        recommended_reason: r.try_get("recommended_reason").map_err(internal)?,
        asked_at: at(&asked)?,
        status: match status.as_str() {
            "open" => QuestionStatus::Open,
            "answered" => QuestionStatus::Answered,
            "left_to_employee" => QuestionStatus::LeftToEmployee,
            other => return Err(internal(format!("unknown status {other}"))),
        },
        answer_choice: answer_choice
            .map(usize::try_from)
            .transpose()
            .map_err(internal)?,
        answer_text: r.try_get("answer_text").map_err(internal)?,
        answered_by: r.try_get("answered_by").map_err(internal)?,
        answered_at: answered_at.as_deref().map(at).transpose()?,
    })
}
