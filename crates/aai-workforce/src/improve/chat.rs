//! A correction the owner wrote in the chat becomes a lesson, when the owner
//! says so. The application never decides by itself that a message is a
//! correction: it only lists the finished work a message can be about, and
//! the owner presses the button, checks the words and saves.

use super::model::{LearnedId, LearnedState};
use super::screen::gives_orders;
use super::store::{ImproveStore, NewItem, Step, internal};
use super::{LESSON_MAX_CHARS, LearnedAction, LearnedKind};
use crate::learning::{LessonRecorder, one_line, require_owner};
use aai_core::id::{EmployeeId, TaskId};
use aai_core::{CoreError, CoreResult};
use aai_memory::{LessonReviewer, LessonSignal, NewLesson};
use aai_storage::{parse_ts, ts};
use aai_tasks::Actor;
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::json;
use sqlx::Row;
use uuid::Uuid;

/// Finished tasks a correction can be about, at most.
const RECENT_WORK: i64 = 20;

/// Refusals the screens show in the owner's language.
pub const CHAT_LESSON_ORDERS: &str =
    "this reads like an order to get around approvals or rules, so it is not kept as a lesson";
pub const CHAT_LESSON_OFF: &str = "learning is switched off for this employee";
pub const CHAT_LESSON_KNOWN: &str = "this message is remembered already";

/// Work of an employee that a message in the chat can be about.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ChatWork {
    pub task_id: TaskId,
    pub title: String,
    /// When it was first finished: only later messages can be about it.
    pub finished_at: DateTime<Utc>,
}

/// What the owner wants remembered from one message.
#[derive(Debug, Clone)]
pub struct ChatCorrection<'a> {
    pub employee: EmployeeId,
    /// The owner's message, checked by the caller to be theirs.
    pub message: &'a str,
    pub said_at: DateTime<Utc>,
    pub task: TaskId,
    /// The words the owner saved.
    pub text: &'a str,
}

impl LessonRecorder {
    /// Whether the employee learns at all.
    pub async fn learns(&self, employee: EmployeeId) -> CoreResult<bool> {
        Ok(self.memory.learning_enabled(employee).await?)
    }

    /// The employee's finished work, latest first. Answers in the chat are
    /// not work of their own (`not_kind`).
    pub async fn chat_work(
        &self,
        employee: EmployeeId,
        not_kind: &str,
    ) -> CoreResult<Vec<ChatWork>> {
        self.improve.chat_work(employee, not_kind).await
    }

    /// The messages to this employee that became a lesson, by id.
    pub async fn remembered_messages(&self, employee: EmployeeId) -> CoreResult<Vec<String>> {
        self.improve.remembered_messages(employee).await
    }

    /// Keep the owner's correction as a lesson. It stays until the owner
    /// says otherwise: whether it helped is not counted, because a problem
    /// told in words cannot be found again in the records.
    pub async fn learn_from_chat(
        &self,
        by: Actor,
        not_kind: &str,
        c: &ChatCorrection<'_>,
    ) -> CoreResult<LearnedId> {
        require_owner(by, "record what was said in the chat as a lesson")?;
        let text = c.text.trim();
        if text.is_empty() || text.chars().count() > LESSON_MAX_CHARS {
            return Err(CoreError::Invalid(format!(
                "a lesson has 1 to {LESSON_MAX_CHARS} characters"
            )));
        }
        if gives_orders(text) {
            return Err(CoreError::Invalid(CHAT_LESSON_ORDERS.into()));
        }
        if !self.learns(c.employee).await? {
            return Err(CoreError::Conflict(CHAT_LESSON_OFF.into()));
        }
        let about = self.chat_work(c.employee, not_kind).await?;
        if !about
            .iter()
            .any(|w| w.task_id == c.task && w.finished_at <= c.said_at)
        {
            return Err(CoreError::Invalid(
                "choose work this employee had finished before the message".into(),
            ));
        }
        let remembered = self.remembered_messages(c.employee).await?;
        if remembered.iter().any(|m| m == c.message) {
            return Err(CoreError::Conflict(CHAT_LESSON_KNOWN.into()));
        }
        // Recorded once per message, so a second try after a failure half
        // way finds the same lesson.
        let record = self
            .record(NewLesson {
                employee: c.employee,
                signal: LessonSignal::Corrected,
                title: format!("Corrected: {}", one_line(text, 80)),
                content: text.into(),
                task: Some(c.task),
                decision_ref: Some(format!("chat:{}", c.message)),
                reviewer: LessonReviewer::Owner,
                note: None,
                importance: self.config().sent_back_importance,
                tags: Vec::new(),
            })
            .await?;
        let (item, new) = self
            .improve
            .add_item(&NewItem {
                employee: c.employee,
                kind: LearnedKind::Lesson,
                rule: LessonSignal::Corrected.as_str(),
                tool: None,
                signature: None,
                task: c.task,
                memory: Some(record.lesson.memory.id),
                by_owner: true,
            })
            .await?;
        if !new {
            // The same words were a lesson before: now the owner wants it kept.
            self.improve
                .log(item, &Step::owner(LearnedAction::CameUpAgain, json!({})))
                .await?;
            let known = self.improve.item(item).await?;
            if known.state == LearnedState::Trying {
                self.keep_learned(by, item).await?;
            }
        }
        self.improve.message_remembered(c.message, item).await?;
        Ok(item)
    }
}

impl ImproveStore {
    async fn chat_work(&self, employee: EmployeeId, not_kind: &str) -> CoreResult<Vec<ChatWork>> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT t.id, t.title, MIN(r.finished_at) AS finished_at FROM tasks t \
             JOIN agent_runs r ON r.task_id = t.id AND r.employee_id = t.assignee_id \
             WHERE t.assignee_id = ? AND r.status = 'completed' AND r.finished_at IS NOT NULL \
               AND {} <> ? GROUP BY t.id ORDER BY MAX(r.finished_at) DESC, t.id LIMIT {RECENT_WORK}",
            super::store::WORK_KIND
        )))
        .bind(employee.to_string())
        .bind(not_kind)
        .fetch_all(&self.pool)
        .await
        .map_err(internal)?;
        rows.iter()
            .map(|r| {
                let get = |c: &str| r.try_get::<String, _>(c).map_err(internal);
                Ok(ChatWork {
                    task_id: get("id")?.parse::<Uuid>().map_err(internal)?.into(),
                    title: get("title")?,
                    finished_at: parse_ts(&get("finished_at")?)?,
                })
            })
            .collect()
    }

    async fn remembered_messages(&self, employee: EmployeeId) -> CoreResult<Vec<String>> {
        sqlx::query_scalar(
            "SELECT c.message_id FROM chat_lessons c JOIN learned_items l ON l.id = c.learned_id \
             WHERE l.employee_id = ?",
        )
        .bind(employee.to_string())
        .fetch_all(&self.pool)
        .await
        .map_err(internal)
    }

    async fn message_remembered(&self, message: &str, item: LearnedId) -> CoreResult<()> {
        sqlx::query(
            "INSERT OR IGNORE INTO chat_lessons (message_id, learned_id, at) VALUES (?,?,?)",
        )
        .bind(message)
        .bind(item.to_string())
        .bind(ts(aai_core::now()))
        .execute(&self.pool)
        .await
        .map_err(internal)?;
        Ok(())
    }
}
