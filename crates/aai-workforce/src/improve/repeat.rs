//! Work a company does again and again. When the same kind of task is done
//! for the third time, the application drafts a skill from the latest run;
//! the draft waits for the owner like every other skill proposal and nobody
//! can use it before that. Counting is by fixed rules, no model is asked.
//!
//! "The same" is narrow on purpose: the same kind of work in the same
//! company with the same words in the title, leaving out numbers and the
//! names of months, so "Report for May 3" and "Report for June 7" are one
//! piece of work.

use super::months::{is_month, leads_to_date};
use super::store::{CHAT_REPLY, ImproveStore, internal};
use crate::learning::LessonRecorder;
use aai_core::CoreResult;
use aai_core::id::{CompanyId, TaskId};
use aai_storage::ts;
use aai_tasks::{Task, TaskCategory, TaskStatus};
use serde::Serialize;
use sqlx::Row;
use uuid::Uuid;

/// Finished tasks from which work counts as repeated.
pub const REPEATED_TIMES: usize = 3;
/// A title needs this many words to say what the work is: "Report" does not.
const MIN_WORDS: usize = 2;
/// Finished tasks looked at, newest first.
const LOOK_BACK: i64 = 500;
const KEY_MAX_CHARS: usize = 300;

/// Repeated work with a drafted skill the owner has not decided on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RepeatedWork {
    pub task_id: TaskId,
    pub task_title: String,
    pub times: u32,
    pub proposal_id: String,
    pub skill_name: String,
}

/// Repeated work this application has claimed and must now draft a skill
/// for, or [`LessonRecorder::drop_repeat`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewRepeat {
    pub company: CompanyId,
    pub times: usize,
    key: String,
}

/// What makes two tasks the same work, or `None` when the title says too little.
fn work_key(kind: &str, title: &str) -> Option<String> {
    let lower = title.to_lowercase();
    let mut words: Vec<&str> = lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty() && !w.chars().any(char::is_numeric) && !is_month(w))
        .collect();
    // "Report for March": without the month, the "for" says nothing.
    while words.last().is_some_and(|w| leads_to_date(w)) {
        words.pop();
    }
    (words.len() >= MIN_WORDS).then(|| {
        format!("{kind}: {}", words.join(" "))
            .chars()
            .take(KEY_MAX_CHARS)
            .collect()
    })
}

fn kind_of(task: &Task) -> &str {
    match task.spec.kind.as_deref() {
        Some(k) if !k.is_empty() && k.parse::<TaskCategory>().is_err() => k,
        _ => task.category.as_str(),
    }
}

impl LessonRecorder {
    /// `task` was just finished: is it work that has now been done several
    /// times and that the owner was not asked about yet? Claims it, so two
    /// tasks finishing together ask once.
    pub async fn notice_repeat(&self, task: &Task) -> CoreResult<Option<NewRepeat>> {
        let (Some(employee), TaskStatus::Completed) = (task.assignee, task.status) else {
            return Ok(None);
        };
        if !self.memory.learning_enabled(employee).await? {
            return Ok(None);
        }
        let kind = kind_of(task);
        // Every answer in the chat has the same title and is not one piece of work.
        if kind == CHAT_REPLY {
            return Ok(None);
        }
        let Some(key) = work_key(kind, &task.title) else {
            return Ok(None);
        };
        let times = self
            .improve
            .finished_titles(task.company, kind)
            .await?
            .iter()
            .filter(|title| work_key(kind, title).as_ref() == Some(&key))
            .count();
        if times < REPEATED_TIMES
            || !self
                .improve
                .claim_repeat(task.company, &key, times, task.id)
                .await?
        {
            return Ok(None);
        }
        Ok(Some(NewRepeat {
            company: task.company,
            times,
            key,
        }))
    }

    /// The draft for this repeated work is waiting for the owner.
    pub async fn repeat_drafted(&self, repeat: &NewRepeat, proposal: &str) -> CoreResult<()> {
        self.improve
            .set_repeat_proposal(repeat.company, &repeat.key, proposal)
            .await
    }

    /// No draft could be made: the next time the work is done, try again.
    pub async fn drop_repeat(&self, repeat: &NewRepeat) -> CoreResult<()> {
        self.improve
            .remove_repeat(repeat.company, &repeat.key)
            .await
    }
}

impl ImproveStore {
    async fn finished_titles(&self, company: CompanyId, kind: &str) -> CoreResult<Vec<String>> {
        sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
            "SELECT t.title FROM tasks t WHERE t.company_id = ? AND t.status = 'completed' AND {} = ? \
             ORDER BY t.completed_at DESC LIMIT {LOOK_BACK}",
            super::store::WORK_KIND
        )))
        .bind(company.to_string())
        .bind(kind)
        .fetch_all(&self.pool)
        .await
        .map_err(internal)
    }

    async fn claim_repeat(
        &self,
        company: CompanyId,
        key: &str,
        times: usize,
        task: TaskId,
    ) -> CoreResult<bool> {
        let r = sqlx::query(
            "INSERT INTO repeated_work (company_id, work_key, times, task_id, at) VALUES (?1,?2,?3,?4,?5) \
             ON CONFLICT (company_id, work_key) DO UPDATE SET times = ?3, task_id = ?4, at = ?5 \
             WHERE repeated_work.proposal_id IS NULL AND repeated_work.at < ?6",
        )
        .bind(company.to_string())
        .bind(key)
        .bind(i64::try_from(times).unwrap_or(i64::MAX))
        .bind(task.to_string())
        .bind(ts(aai_core::now()))
        // A claim nobody finished (the app was closed meanwhile) is free again.
        .bind(ts(aai_core::now() - chrono::Duration::minutes(10)))
        .execute(&self.pool)
        .await
        .map_err(internal)?;
        Ok(r.rows_affected() > 0)
    }

    async fn set_repeat_proposal(
        &self,
        company: CompanyId,
        key: &str,
        proposal: &str,
    ) -> CoreResult<()> {
        sqlx::query(
            "UPDATE repeated_work SET proposal_id = ? WHERE company_id = ? AND work_key = ?",
        )
        .bind(proposal)
        .bind(company.to_string())
        .bind(key)
        .execute(&self.pool)
        .await
        .map_err(internal)?;
        Ok(())
    }

    async fn remove_repeat(&self, company: CompanyId, key: &str) -> CoreResult<()> {
        sqlx::query(
            "DELETE FROM repeated_work WHERE company_id = ? AND work_key = ? AND proposal_id IS NULL",
        )
        .bind(company.to_string())
        .bind(key)
        .execute(&self.pool)
        .await
        .map_err(internal)?;
        Ok(())
    }

    /// Repeated work whose drafted skill waits for the owner, newest first.
    pub(crate) async fn repeated(&self, company: CompanyId) -> CoreResult<Vec<RepeatedWork>> {
        let rows = sqlx::query(
            "SELECT r.times, r.task_id, t.title, p.id AS proposal_id, p.skill_name FROM repeated_work r \
             JOIN skill_proposals p ON p.id = r.proposal_id JOIN tasks t ON t.id = r.task_id \
             WHERE r.company_id = ? AND p.state = 'pending' ORDER BY r.at DESC",
        )
        .bind(company.to_string())
        .fetch_all(&self.pool)
        .await
        .map_err(internal)?;
        rows.iter()
            .map(|r| {
                let get = |c: &str| r.try_get::<String, _>(c).map_err(internal);
                let times: i64 = r.try_get("times").map_err(internal)?;
                Ok(RepeatedWork {
                    task_id: get("task_id")?.parse::<Uuid>().map_err(internal)?.into(),
                    task_title: get("title")?,
                    times: u32::try_from(times).unwrap_or(u32::MAX),
                    proposal_id: get("proposal_id")?,
                    skill_name: get("skill_name")?,
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::work_key;

    #[test]
    fn numbers_do_not_make_work_different_and_short_titles_say_nothing() {
        let a = work_key("other", "Weekly report 51 (2026-12-14)");
        assert_eq!(a, work_key("other", "weekly report: 52, 2026-12-21"));
        assert_eq!(a.as_deref(), Some("other: weekly report"));
        assert_ne!(a, work_key("documentation", "Weekly report 51"));
        assert_ne!(a, work_key("other", "Weekly sales report"));
        // Dates written with the month's name, in the owner's language.
        for (a, b) in [
            ("Sales report May 2026", "Sales report, 3 June"),
            ("Sales report for March", "Sales report from 3 June"),
            (
                "Raport sprzedaży za grudzień",
                "Raport sprzedaży, 21 stycznia",
            ),
            ("Звіт продажів за травень", "Звіт продажів, 3 червня"),
            ("Informe de ventas enero", "Informe de ventas marzo"),
            ("Bericht Umsatz März", "Bericht Umsatz Dezember"),
        ] {
            assert_eq!(work_key("other", a), work_key("other", b), "{a}");
            assert!(work_key("other", a).is_some());
        }
        assert_eq!(work_key("other", "Report December"), None);
        assert_eq!(work_key("other", "Report 12"), None);
        assert_eq!(work_key("other", "Report for March"), None);
        assert!(work_key("other", "Raport o sprzedaży").is_some());
    }
}
