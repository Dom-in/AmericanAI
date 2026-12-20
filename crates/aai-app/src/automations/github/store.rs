//! Persistence of GitHub watches and what was done with each item
//! (migration 0092). No issue or comment text is stored here.

use super::GitHubEvent;
use super::parse::Item;
use aai_automation::{WorkflowId, WorkflowRunId};
use aai_core::{CoreError, CoreResult};
use aai_git::RepositoryId;
use aai_storage::sqlx::{self, Row, SqlitePool, sqlite::SqliteRow};
use aai_storage::{parse_ts, ts};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// Items are kept this long for the screen; checks look back one day.
const KEEP_DAYS: i64 = 30;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Person {
    pub login: String,
    pub id: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Watch {
    pub workflow_id: WorkflowId,
    pub repository_id: RepositoryId,
    pub event: GitHubEvent,
    pub label: Option<String>,
    pub people: Vec<Person>,
    pub baseline_at: Option<DateTime<Utc>>,
    pub start_after: Option<DateTime<Utc>>,
    pub newest_item_at: Option<DateTime<Utc>>,
    pub etag: Option<String>,
    pub next_check_at: Option<DateTime<Utc>>,
    pub rate_limited_until: Option<DateTime<Utc>>,
    pub consecutive_errors: u32,
    pub last_error: Option<String>,
    pub last_checked_at: Option<DateTime<Utc>>,
}

impl Watch {
    pub(super) fn new(
        workflow_id: WorkflowId,
        repository_id: RepositoryId,
        event: GitHubEvent,
        label: Option<String>,
        people: Vec<Person>,
    ) -> Self {
        Self {
            workflow_id,
            repository_id,
            event,
            label,
            people,
            baseline_at: None,
            start_after: None,
            newest_item_at: None,
            etag: None,
            next_check_at: None,
            rate_limited_until: None,
            consecutive_errors: 0,
            last_error: None,
            last_checked_at: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GitHubItemOutcome {
    Started,
    /// Tried again by a later check (run limit reached, emergency stop).
    Waiting,
    /// By someone who is not on the list.
    Ignored,
    Skipped,
}

impl GitHubItemOutcome {
    const ALL: [Self; 4] = [Self::Started, Self::Waiting, Self::Ignored, Self::Skipped];

    fn as_str(self) -> &'static str {
        match self {
            Self::Started => "started",
            Self::Waiting => "waiting",
            Self::Ignored => "ignored",
            Self::Skipped => "skipped",
        }
    }
}

/// One thing that happened on GitHub and what came of it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct GitHubItemView {
    /// Issue or pull request number.
    pub number: i64,
    /// GitHub login; plain text.
    pub actor: Option<String>,
    pub at: DateTime<Utc>,
    pub outcome: GitHubItemOutcome,
    pub reason: Option<String>,
    pub run_id: Option<String>,
}

fn db(e: sqlx::Error) -> CoreError {
    CoreError::from(aai_storage::StorageError::from(e))
}

fn corrupt(what: &str) -> CoreError {
    CoreError::Storage(format!("corrupt GitHub watch record: {what}"))
}

fn time(r: &SqliteRow, col: &str) -> CoreResult<Option<DateTime<Utc>>> {
    r.try_get::<Option<String>, _>(col)
        .map_err(db)?
        .map(|s| parse_ts(&s).map_err(CoreError::from))
        .transpose()
}

fn watch_from(r: &SqliteRow) -> CoreResult<Watch> {
    let s = |col: &str| r.try_get::<String, _>(col).map_err(db);
    let event = s("event")?;
    Ok(Watch {
        workflow_id: s("workflow_id")?.parse().map_err(|_| corrupt("workflow"))?,
        repository_id: s("repository_id")?
            .parse()
            .map_err(|_| corrupt("repository"))?,
        event: GitHubEvent::ALL
            .into_iter()
            .find(|e| e.as_str() == event)
            .ok_or_else(|| corrupt("event"))?,
        label: r.try_get("label").map_err(db)?,
        people: serde_json::from_str(&s("people")?).map_err(|_| corrupt("people"))?,
        baseline_at: time(r, "baseline_at")?,
        start_after: time(r, "start_after")?,
        newest_item_at: time(r, "newest_item_at")?,
        etag: r.try_get("etag").map_err(db)?,
        next_check_at: time(r, "next_check_at")?,
        rate_limited_until: time(r, "rate_limited_until")?,
        consecutive_errors: r.try_get("consecutive_errors").map_err(db)?,
        last_error: r.try_get("last_error").map_err(db)?,
        last_checked_at: time(r, "last_checked_at")?,
    })
}

#[derive(Clone)]
pub(super) struct WatchStore {
    pool: SqlitePool,
}

impl WatchStore {
    pub(super) fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    pub(super) async fn insert(&self, w: &Watch, now: DateTime<Utc>) -> CoreResult<()> {
        let people = serde_json::to_string(&w.people).map_err(|_| corrupt("people"))?;
        sqlx::query(
            "INSERT INTO github_watches (workflow_id, repository_id, event, label, people, created_at)
             VALUES (?,?,?,?,?,?)",
        )
        .bind(w.workflow_id.to_string())
        .bind(w.repository_id.to_string())
        .bind(w.event.as_str())
        .bind(&w.label)
        .bind(people)
        .bind(ts(now))
        .execute(&self.pool)
        .await
        .map_err(db)?;
        Ok(())
    }

    /// Every watch, the longest unchecked first.
    pub(super) async fn all(&self) -> CoreResult<Vec<Watch>> {
        let rows = sqlx::query(
            "SELECT * FROM github_watches
             ORDER BY next_check_at IS NOT NULL, next_check_at, workflow_id",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        rows.iter().map(watch_from).collect()
    }

    pub(super) async fn delete(&self, id: WorkflowId) -> CoreResult<()> {
        sqlx::query("DELETE FROM github_watches WHERE workflow_id=?")
            .bind(id.to_string())
            .execute(&self.pool)
            .await
            .map_err(db)?;
        Ok(())
    }

    /// The automation is switched off: forget the position, so switching it
    /// on again starts from then, and give up on what was waiting.
    pub(super) async fn reset(&self, id: WorkflowId) -> CoreResult<()> {
        sqlx::query(
            "UPDATE github_watch_items SET outcome='skipped', reason='It was switched off.'
             WHERE workflow_id=? AND outcome='waiting'",
        )
        .bind(id.to_string())
        .execute(&self.pool)
        .await
        .map_err(db)?;
        sqlx::query(
            "UPDATE github_watches SET baseline_at=NULL, start_after=NULL, newest_item_at=NULL,
               etag=NULL, next_check_at=NULL, consecutive_errors=0, last_error=NULL
             WHERE workflow_id=?",
        )
        .bind(id.to_string())
        .execute(&self.pool)
        .await
        .map_err(db)?;
        Ok(())
    }

    /// Save the result of a check.
    pub(super) async fn save(&self, w: &Watch) -> CoreResult<()> {
        sqlx::query(
            "UPDATE github_watches SET baseline_at=?, start_after=?, newest_item_at=?, etag=?,
               next_check_at=?, rate_limited_until=?, consecutive_errors=?, last_error=?,
               last_checked_at=? WHERE workflow_id=?",
        )
        .bind(w.baseline_at.map(ts))
        .bind(w.start_after.map(ts))
        .bind(w.newest_item_at.map(ts))
        .bind(&w.etag)
        .bind(w.next_check_at.map(ts))
        .bind(w.rate_limited_until.map(ts))
        .bind(w.consecutive_errors)
        .bind(&w.last_error)
        .bind(w.last_checked_at.map(ts))
        .bind(w.workflow_id.to_string())
        .execute(&self.pool)
        .await
        .map_err(db)?;
        Ok(())
    }

    /// GitHub limits requests per account: hold every watch of the account
    /// this repository is connected through.
    pub(super) async fn hold_account(
        &self,
        repo: RepositoryId,
        until: DateTime<Utc>,
    ) -> CoreResult<()> {
        sqlx::query(
            "UPDATE github_watches SET rate_limited_until=? WHERE repository_id IN
               (SELECT id FROM git_repositories WHERE account_id =
                  (SELECT account_id FROM git_repositories WHERE id=?))",
        )
        .bind(ts(until))
        .bind(repo.to_string())
        .execute(&self.pool)
        .await
        .map_err(db)?;
        Ok(())
    }

    /// Ids already dealt with. Waiting items are not: they are tried again.
    pub(super) async fn settled(
        &self,
        id: WorkflowId,
        since: DateTime<Utc>,
    ) -> CoreResult<HashSet<i64>> {
        let ids: Vec<i64> = sqlx::query_scalar(
            "SELECT item_id FROM github_watch_items
             WHERE workflow_id=? AND happened_at>=? AND outcome<>'waiting'",
        )
        .bind(id.to_string())
        .bind(ts(since))
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        Ok(ids.into_iter().collect())
    }

    pub(super) async fn record(
        &self,
        id: WorkflowId,
        item: &Item,
        outcome: GitHubItemOutcome,
        reason: Option<&str>,
        run: Option<WorkflowRunId>,
    ) -> CoreResult<()> {
        sqlx::query(
            "INSERT INTO github_watch_items
               (workflow_id, item_id, number, actor, happened_at, outcome, reason, run_id, recorded_at)
             VALUES (?,?,?,?,?,?,?,?,?)
             ON CONFLICT (workflow_id, item_id) DO UPDATE SET outcome=excluded.outcome,
               reason=excluded.reason, run_id=excluded.run_id, recorded_at=excluded.recorded_at",
        )
        .bind(id.to_string())
        .bind(item.id)
        .bind(item.number)
        .bind(item.actor.as_ref().map(|(login, _)| login))
        .bind(ts(item.at))
        .bind(outcome.as_str())
        .bind(reason)
        .bind(run.map(|r| r.to_string()))
        .bind(ts(aai_core::now()))
        .execute(&self.pool)
        .await
        .map_err(db)?;
        Ok(())
    }

    /// Give up on items that waited past the look-back, and drop old records.
    pub(super) async fn expire(
        &self,
        waiting_before: DateTime<Utc>,
        now: DateTime<Utc>,
    ) -> CoreResult<()> {
        sqlx::query(
            "UPDATE github_watch_items SET outcome='skipped', reason='It waited for more than a day.'
             WHERE outcome='waiting' AND happened_at<?",
        )
        .bind(ts(waiting_before))
        .execute(&self.pool)
        .await
        .map_err(db)?;
        sqlx::query("DELETE FROM github_watch_items WHERE happened_at<?")
            .bind(ts(now - chrono::Duration::days(KEEP_DAYS)))
            .execute(&self.pool)
            .await
            .map_err(db)?;
        Ok(())
    }

    pub(super) async fn recent(
        &self,
        id: WorkflowId,
        limit: u32,
    ) -> CoreResult<Vec<GitHubItemView>> {
        let rows = sqlx::query(
            "SELECT * FROM github_watch_items WHERE workflow_id=?
             ORDER BY happened_at DESC, item_id DESC LIMIT ?",
        )
        .bind(id.to_string())
        .bind(limit)
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        rows.iter()
            .map(|r| {
                let outcome: String = r.try_get("outcome").map_err(db)?;
                Ok(GitHubItemView {
                    number: r.try_get("number").map_err(db)?,
                    actor: r.try_get("actor").map_err(db)?,
                    at: time(r, "happened_at")?.ok_or_else(|| corrupt("time"))?,
                    outcome: GitHubItemOutcome::ALL
                        .into_iter()
                        .find(|o| o.as_str() == outcome)
                        .ok_or_else(|| corrupt("outcome"))?,
                    reason: r.try_get("reason").map_err(db)?,
                    run_id: r.try_get("run_id").map_err(db)?,
                })
            })
            .collect()
    }
}
