//! Persistence (migration 0109).

use super::UpdateEvent;
use super::github::{Position, Update};
use aai_core::id::CompanyId;
use aai_core::{CoreError, CoreResult};
use aai_git::RepositoryId;
use aai_storage::sqlx::{self, Row, SqliteConnection, SqlitePool, sqlite::SqliteRow};
use aai_storage::{begin_write, parse_ts, ts};
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use uuid::Uuid;

/// Settled items are kept this long: for the screen, and so that nothing is
/// posted twice (checks look back one day).
const KEEP_DAYS: i64 = 30;

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Post {
    pub id: Uuid,
    pub name: String,
    pub webhook_id: String,
    pub enabled: bool,
    pub events: BTreeSet<UpdateEvent>,
    pub company: Option<CompanyId>,
    pub work_since: DateTime<Utc>,
    pub revision: i64,
    pub blocked_until: Option<DateTime<Utc>>,
    pub failures: u32,
    pub refused: bool,
    pub last_error: Option<String>,
    pub last_posted_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct RepoRow {
    pub repository_id: RepositoryId,
    pub private_ok: bool,
    pub is_private: Option<bool>,
    pub position: Position,
    pub next_check_at: Option<DateTime<Utc>>,
    pub rate_limited_until: Option<DateTime<Utc>>,
    pub consecutive_errors: u32,
    pub last_error: Option<String>,
    pub last_checked_at: Option<DateTime<Utc>>,
}

impl RepoRow {
    pub(super) fn new(repository_id: RepositoryId, private_ok: bool, is_private: bool) -> Self {
        Self {
            repository_id,
            private_ok,
            is_private: Some(is_private),
            position: Position::default(),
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
pub enum ItemState {
    Queued,
    /// Handed to Discord; the answer is not known yet.
    Sending,
    Posted,
    Skipped,
    /// Discord did not confirm it. Not sent again, so it cannot appear twice.
    Unknown,
}

impl ItemState {
    const ALL: [Self; 5] = [
        Self::Queued,
        Self::Sending,
        Self::Posted,
        Self::Skipped,
        Self::Unknown,
    ];

    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Sending => "sending",
            Self::Posted => "posted",
            Self::Skipped => "skipped",
            Self::Unknown => "unknown",
        }
    }
}

/// Why an update was not posted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SkipReason {
    SwitchedOff,
    /// The repository is private and the owner did not say yes to that.
    Private,
    TooOld,
    TooMany,
    /// Somebody already answered.
    NoLongerWaiting,
    /// Discord did not accept the message.
    Rejected,
}

impl SkipReason {
    const ALL: [Self; 6] = [
        Self::SwitchedOff,
        Self::Private,
        Self::TooOld,
        Self::TooMany,
        Self::NoLongerWaiting,
        Self::Rejected,
    ];

    fn as_str(self) -> &'static str {
        match self {
            Self::SwitchedOff => "switched_off",
            Self::Private => "private",
            Self::TooOld => "too_old",
            Self::TooMany => "too_many",
            Self::NoLongerWaiting => "no_longer_waiting",
            Self::Rejected => "rejected",
        }
    }
}

/// One update and what came of it, for the screen.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ItemView {
    pub event: UpdateEvent,
    /// `owner/name #12`; plain text.
    pub label: String,
    pub at: DateTime<Utc>,
    pub state: ItemState,
    pub reason: Option<SkipReason>,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct QueuedItem {
    pub key: String,
    pub event: UpdateEvent,
    pub repository_id: Option<RepositoryId>,
    pub label: String,
    pub body: String,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct FinishedTask {
    pub id: String,
    pub title: String,
    pub employee: Option<String>,
    pub at: DateTime<Utc>,
}

fn db(e: sqlx::Error) -> CoreError {
    CoreError::from(aai_storage::StorageError::from(e))
}

fn corrupt(what: &str) -> CoreError {
    CoreError::Storage(format!("corrupt update post record: {what}"))
}

fn col<T>(r: &SqliteRow, name: &str) -> CoreResult<T>
where
    T: for<'a> sqlx::Decode<'a, sqlx::Sqlite> + sqlx::Type<sqlx::Sqlite>,
{
    r.try_get(name).map_err(db)
}

fn time(r: &SqliteRow, name: &str) -> CoreResult<Option<DateTime<Utc>>> {
    col::<Option<String>>(r, name)?
        .map(|s| parse_ts(&s).map_err(CoreError::from))
        .transpose()
}

fn event(s: &str) -> CoreResult<UpdateEvent> {
    UpdateEvent::ALL
        .into_iter()
        .find(|e| e.as_str() == s)
        .ok_or_else(|| corrupt("event"))
}

fn post_from(r: &SqliteRow) -> CoreResult<Post> {
    Ok(Post {
        id: col::<String>(r, "id")?.parse().map_err(|_| corrupt("id"))?,
        name: col(r, "name")?,
        webhook_id: col(r, "webhook_id")?,
        enabled: col(r, "enabled")?,
        events: serde_json::from_str(&col::<String>(r, "events")?)
            .map_err(|_| corrupt("events"))?,
        company: col::<Option<String>>(r, "company_id")?
            .map(|s| s.parse().map_err(|_| corrupt("company")))
            .transpose()?,
        work_since: time(r, "work_since")?.ok_or_else(|| corrupt("work_since"))?,
        revision: col(r, "revision")?,
        blocked_until: time(r, "blocked_until")?,
        failures: col(r, "failures")?,
        refused: col(r, "refused")?,
        last_error: col(r, "last_error")?,
        last_posted_at: time(r, "last_posted_at")?,
    })
}

fn repo_from(r: &SqliteRow) -> CoreResult<RepoRow> {
    Ok(RepoRow {
        repository_id: col::<String>(r, "repository_id")?
            .parse()
            .map_err(|_| corrupt("repository"))?,
        private_ok: col(r, "private_ok")?,
        is_private: col(r, "is_private")?,
        position: serde_json::from_str(&col::<String>(r, "position")?)
            .map_err(|_| corrupt("position"))?,
        next_check_at: time(r, "next_check_at")?,
        rate_limited_until: time(r, "rate_limited_until")?,
        consecutive_errors: col(r, "consecutive_errors")?,
        last_error: col(r, "last_error")?,
        last_checked_at: time(r, "last_checked_at")?,
    })
}

fn json<T: Serialize>(v: &T) -> CoreResult<String> {
    serde_json::to_string(v).map_err(|e| CoreError::Internal(e.to_string()))
}

#[derive(Clone)]
pub(super) struct Store {
    pool: SqlitePool,
}

impl Store {
    pub(super) fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    pub(super) async fn all(&self) -> CoreResult<Vec<Post>> {
        let rows = sqlx::query("SELECT * FROM update_posts ORDER BY created_at, id")
            .fetch_all(&self.pool)
            .await
            .map_err(db)?;
        rows.iter().map(post_from).collect()
    }

    pub(super) async fn get(&self, id: Uuid) -> CoreResult<Option<Post>> {
        sqlx::query("SELECT * FROM update_posts WHERE id=?")
            .bind(id.to_string())
            .fetch_optional(&self.pool)
            .await
            .map_err(db)?
            .as_ref()
            .map(post_from)
            .transpose()
    }

    /// The repositories of one connection, the longest unchecked first.
    pub(super) async fn repos(&self, id: Uuid) -> CoreResult<Vec<RepoRow>> {
        let rows = sqlx::query(
            "SELECT * FROM update_post_repos WHERE post_id=?
             ORDER BY next_check_at IS NOT NULL, next_check_at, repository_id",
        )
        .bind(id.to_string())
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        rows.iter().map(repo_from).collect()
    }

    pub(super) async fn insert(
        &self,
        p: &Post,
        repos: &[RepoRow],
        now: DateTime<Utc>,
    ) -> CoreResult<()> {
        let mut tx = begin_write(&self.pool).await.map_err(db)?;
        sqlx::query(
            "INSERT INTO update_posts (id, name, webhook_id, enabled, events, company_id, work_since, created_at)
             VALUES (?,?,?,?,?,?,?,?)",
        )
        .bind(p.id.to_string())
        .bind(&p.name)
        .bind(&p.webhook_id)
        .bind(p.enabled)
        .bind(json(&p.events)?)
        .bind(p.company.map(|c| c.to_string()))
        .bind(ts(p.work_since))
        .bind(ts(now))
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        for r in repos {
            insert_repo(&mut tx, p.id, r).await?;
        }
        tx.commit().await.map_err(db)
    }

    /// Save a change by the owner: what is queued for something that was
    /// taken away is dropped, and every list is read from now on.
    pub(super) async fn change(
        &self,
        p: &Post,
        repos: &[RepoRow],
        now: DateTime<Utc>,
    ) -> CoreResult<()> {
        let mut tx = begin_write(&self.pool).await.map_err(db)?;
        sqlx::query(
            "UPDATE update_posts SET name=?, webhook_id=?, enabled=?, events=?, company_id=?, work_since=?,
               revision=revision+1, blocked_until=?, failures=0, refused=0, last_error=NULL WHERE id=?",
        )
        .bind(&p.name)
        .bind(&p.webhook_id)
        .bind(p.enabled)
        .bind(json(&p.events)?)
        .bind(p.company.map(|c| c.to_string()))
        .bind(ts(p.work_since))
        .bind(p.blocked_until.map(ts))
        .bind(p.id.to_string())
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        sqlx::query("DELETE FROM update_post_repos WHERE post_id=?")
            .bind(p.id.to_string())
            .execute(&mut *tx)
            .await
            .map_err(db)?;
        for r in repos {
            insert_repo(&mut tx, p.id, r).await?;
        }
        for i in queued(&mut tx, p.id).await? {
            let keep = p.enabled
                && p.events.contains(&i.event)
                && match i.repository_id {
                    Some(id) => repos.iter().any(|r| r.repository_id == id),
                    None => p.company.is_some(),
                };
            if !keep {
                settle(
                    &mut tx,
                    p.id,
                    &i.key,
                    ItemState::Skipped,
                    Some(SkipReason::SwitchedOff),
                    now,
                )
                .await?;
            }
        }
        tx.commit().await.map_err(db)
    }

    pub(super) async fn delete(&self, id: Uuid) -> CoreResult<()> {
        sqlx::query("DELETE FROM update_posts WHERE id=?")
            .bind(id.to_string())
            .execute(&self.pool)
            .await
            .map_err(db)?;
        Ok(())
    }

    /// Save a check of a repository and queue what it found, in one step: a
    /// crash can neither lose nor repeat an update. Does nothing when the
    /// owner changed the connection meanwhile.
    pub(super) async fn save_check(
        &self,
        post: &Post,
        r: &RepoRow,
        found: &[Update],
        now: DateTime<Utc>,
    ) -> CoreResult<()> {
        let mut tx = begin_write(&self.pool).await.map_err(db)?;
        let saved = sqlx::query(
            "UPDATE update_post_repos SET is_private=?, position=?, next_check_at=?, rate_limited_until=?,
               consecutive_errors=?, last_error=?, last_checked_at=?
             WHERE post_id=? AND repository_id=?
               AND (SELECT revision FROM update_posts WHERE id=post_id)=?",
        )
        .bind(r.is_private)
        .bind(json(&r.position)?)
        .bind(r.next_check_at.map(ts))
        .bind(r.rate_limited_until.map(ts))
        .bind(r.consecutive_errors)
        .bind(&r.last_error)
        .bind(r.last_checked_at.map(ts))
        .bind(post.id.to_string())
        .bind(r.repository_id.to_string())
        .bind(post.revision)
        .execute(&mut *tx)
        .await
        .map_err(db)?
        .rows_affected();
        if saved == 0 {
            return Ok(());
        }
        for u in found {
            enqueue(&mut tx, post.id, Some(r.repository_id), u, now).await?;
        }
        tx.commit().await.map_err(db)
    }

    /// Queue updates that do not come from a repository.
    pub(super) async fn queue_work(
        &self,
        post: &Post,
        found: &[Update],
        now: DateTime<Utc>,
    ) -> CoreResult<()> {
        let mut tx = begin_write(&self.pool).await.map_err(db)?;
        let current: Option<i64> =
            sqlx::query_scalar("SELECT revision FROM update_posts WHERE id=?")
                .bind(post.id.to_string())
                .fetch_optional(&mut *tx)
                .await
                .map_err(db)?;
        if current != Some(post.revision) {
            return Ok(());
        }
        for u in found {
            enqueue(&mut tx, post.id, None, u, now).await?;
        }
        tx.commit().await.map_err(db)
    }

    /// GitHub limits requests per account: hold every repository connected
    /// through the same account as this one.
    pub(super) async fn hold_account(
        &self,
        repo: RepositoryId,
        until: DateTime<Utc>,
    ) -> CoreResult<()> {
        sqlx::query(
            "UPDATE update_post_repos SET rate_limited_until=? WHERE repository_id IN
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

    /// What is waiting, oldest first.
    pub(super) async fn queued(&self, id: Uuid) -> CoreResult<Vec<QueuedItem>> {
        let mut c = self.pool.acquire().await.map_err(db)?;
        queued(&mut c, id).await
    }

    /// Mark items as handed to Discord, before they are. False when the owner
    /// changed or switched off the connection meanwhile: then send nothing.
    pub(super) async fn begin_send(
        &self,
        post: &Post,
        keys: &[&str],
        now: DateTime<Utc>,
    ) -> CoreResult<bool> {
        let mut tx = begin_write(&self.pool).await.map_err(db)?;
        let current: Option<i64> =
            sqlx::query_scalar("SELECT revision FROM update_posts WHERE id=? AND enabled=1")
                .bind(post.id.to_string())
                .fetch_optional(&mut *tx)
                .await
                .map_err(db)?;
        if current != Some(post.revision) {
            return Ok(false);
        }
        for key in keys {
            let n = sqlx::query(
                "UPDATE update_post_items SET state='sending', recorded_at=?
                 WHERE post_id=? AND item_key=? AND state='queued'",
            )
            .bind(ts(now))
            .bind(post.id.to_string())
            .bind(key)
            .execute(&mut *tx)
            .await
            .map_err(db)?
            .rows_affected();
            if n != 1 {
                return Ok(false);
            }
        }
        tx.commit().await.map_err(db)?;
        Ok(true)
    }

    /// Discord did not take them: they wait again.
    pub(super) async fn requeue(&self, id: Uuid, keys: &[&str]) -> CoreResult<()> {
        let mut tx = begin_write(&self.pool).await.map_err(db)?;
        for key in keys {
            sqlx::query("UPDATE update_post_items SET state='queued' WHERE post_id=? AND item_key=? AND state='sending'")
                .bind(id.to_string())
                .bind(key)
                .execute(&mut *tx)
                .await
                .map_err(db)?;
        }
        tx.commit().await.map_err(db)
    }

    pub(super) async fn settle(
        &self,
        id: Uuid,
        keys: &[&str],
        state: ItemState,
        reason: Option<SkipReason>,
        now: DateTime<Utc>,
    ) -> CoreResult<()> {
        let mut tx = begin_write(&self.pool).await.map_err(db)?;
        for key in keys {
            settle(&mut tx, id, key, state, reason, now).await?;
        }
        tx.commit().await.map_err(db)
    }

    /// The outcome of a message for the connection itself. A change by the
    /// owner meanwhile wins.
    pub(super) async fn save_delivery(&self, p: &Post) -> CoreResult<()> {
        sqlx::query(
            "UPDATE update_posts SET blocked_until=?, failures=?, refused=?, last_error=?, last_posted_at=?
             WHERE id=? AND revision=?",
        )
        .bind(p.blocked_until.map(ts))
        .bind(p.failures)
        .bind(p.refused)
        .bind(&p.last_error)
        .bind(p.last_posted_at.map(ts))
        .bind(p.id.to_string())
        .bind(p.revision)
        .execute(&self.pool)
        .await
        .map_err(db)?;
        Ok(())
    }

    /// Items still marked as sending when no pass is running: the app closed
    /// before Discord answered. They may be in the channel, so they are not
    /// sent again. Also gives up on old items and drops old records.
    pub(super) async fn tidy(
        &self,
        waiting_since: DateTime<Utc>,
        now: DateTime<Utc>,
    ) -> CoreResult<()> {
        sqlx::query(
            "UPDATE update_post_items SET state='unknown', body=NULL WHERE state='sending'",
        )
        .execute(&self.pool)
        .await
        .map_err(db)?;
        sqlx::query(
            "UPDATE update_post_items SET state='skipped', reason='too_old', body=NULL
             WHERE state='queued' AND happened_at<?",
        )
        .bind(ts(waiting_since))
        .execute(&self.pool)
        .await
        .map_err(db)?;
        sqlx::query("DELETE FROM update_post_items WHERE recorded_at<?")
            .bind(ts(now - Duration::days(KEEP_DAYS)))
            .execute(&self.pool)
            .await
            .map_err(db)?;
        Ok(())
    }

    pub(super) async fn recent(&self, id: Uuid, limit: u32) -> CoreResult<Vec<ItemView>> {
        let rows = sqlx::query(
            "SELECT * FROM update_post_items WHERE post_id=? ORDER BY happened_at DESC, item_key LIMIT ?",
        )
        .bind(id.to_string())
        .bind(limit)
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        rows.iter()
            .map(|r| {
                let state: String = col(r, "state")?;
                let reason: Option<String> = col(r, "reason")?;
                Ok(ItemView {
                    event: event(&col::<String>(r, "event")?)?,
                    label: col(r, "label")?,
                    at: time(r, "happened_at")?.ok_or_else(|| corrupt("time"))?,
                    state: ItemState::ALL
                        .into_iter()
                        .find(|s| s.as_str() == state)
                        .ok_or_else(|| corrupt("state"))?,
                    reason: reason
                        .and_then(|s| SkipReason::ALL.into_iter().find(|r| r.as_str() == s)),
                })
            })
            .collect()
    }

    pub(super) async fn waiting(&self, id: Uuid) -> CoreResult<i64> {
        sqlx::query_scalar(
            "SELECT COUNT(*) FROM update_post_items WHERE post_id=? AND state='queued'",
        )
        .bind(id.to_string())
        .fetch_one(&self.pool)
        .await
        .map_err(db)
    }

    /// Tasks of a company that were finished after an instant, oldest first.
    /// Parts of a bigger task are left out.
    pub(super) async fn finished_tasks(
        &self,
        company: CompanyId,
        after: DateTime<Utc>,
    ) -> CoreResult<Vec<FinishedTask>> {
        let rows = sqlx::query(
            "SELECT t.id, t.title, e.name AS employee, t.completed_at FROM tasks t
             LEFT JOIN employees e ON e.id=t.assignee_id
             WHERE t.company_id=? AND t.status='completed' AND t.parent_id IS NULL AND t.completed_at>?
             ORDER BY t.completed_at DESC LIMIT 100",
        )
        .bind(company.to_string())
        .bind(ts(after))
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        rows.iter()
            .rev()
            .map(|r| {
                Ok(FinishedTask {
                    id: col(r, "id")?,
                    title: col(r, "title")?,
                    employee: col(r, "employee")?,
                    at: time(r, "completed_at")?.ok_or_else(|| corrupt("time"))?,
                })
            })
            .collect()
    }
}

async fn insert_repo(c: &mut SqliteConnection, post: Uuid, r: &RepoRow) -> CoreResult<()> {
    sqlx::query(
        "INSERT INTO update_post_repos (post_id, repository_id, private_ok, is_private, position, next_check_at,
           rate_limited_until, consecutive_errors, last_error, last_checked_at)
         VALUES (?,?,?,?,?,?,?,?,?,?)",
    )
    .bind(post.to_string())
    .bind(r.repository_id.to_string())
    .bind(r.private_ok)
    .bind(r.is_private)
    .bind(json(&r.position)?)
    .bind(r.next_check_at.map(ts))
    .bind(r.rate_limited_until.map(ts))
    .bind(r.consecutive_errors)
    .bind(&r.last_error)
    .bind(r.last_checked_at.map(ts))
    .execute(c)
    .await
    .map_err(db)?;
    Ok(())
}

async fn enqueue(
    c: &mut SqliteConnection,
    post: Uuid,
    repo: Option<RepositoryId>,
    u: &Update,
    now: DateTime<Utc>,
) -> CoreResult<()> {
    // Pull request 12 exists in every repository.
    let key = match repo {
        Some(r) => format!("{r}:{}", u.key),
        None => u.key.clone(),
    };
    sqlx::query(
        "INSERT INTO update_post_items (post_id, item_key, repository_id, event, label, body, happened_at, state, recorded_at)
         VALUES (?,?,?,?,?,?,?,'queued',?) ON CONFLICT (post_id, item_key) DO NOTHING",
    )
    .bind(post.to_string())
    .bind(key)
    .bind(repo.map(|r| r.to_string()))
    .bind(u.event.as_str())
    .bind(&u.label)
    .bind(&u.body)
    .bind(ts(u.at))
    .bind(ts(now))
    .execute(c)
    .await
    .map_err(db)?;
    Ok(())
}

async fn queued(c: &mut SqliteConnection, id: Uuid) -> CoreResult<Vec<QueuedItem>> {
    let rows = sqlx::query(
        "SELECT * FROM update_post_items WHERE post_id=? AND state='queued' ORDER BY happened_at, item_key",
    )
    .bind(id.to_string())
    .fetch_all(c)
    .await
    .map_err(db)?;
    rows.iter()
        .map(|r| {
            Ok(QueuedItem {
                key: col(r, "item_key")?,
                event: event(&col::<String>(r, "event")?)?,
                repository_id: col::<Option<String>>(r, "repository_id")?
                    .map(|s| s.parse().map_err(|_| corrupt("repository")))
                    .transpose()?,
                label: col(r, "label")?,
                body: col::<Option<String>>(r, "body")?.ok_or_else(|| corrupt("body"))?,
            })
        })
        .collect()
}

async fn settle(
    c: &mut SqliteConnection,
    post: Uuid,
    key: &str,
    state: ItemState,
    reason: Option<SkipReason>,
    now: DateTime<Utc>,
) -> CoreResult<()> {
    sqlx::query(
        "UPDATE update_post_items SET state=?, reason=?, body=NULL, recorded_at=? WHERE post_id=? AND item_key=?",
    )
    .bind(state.as_str())
    .bind(reason.map(SkipReason::as_str))
    .bind(ts(now))
    .bind(post.to_string())
    .bind(key)
    .execute(c)
    .await
    .map_err(db)?;
    Ok(())
}
