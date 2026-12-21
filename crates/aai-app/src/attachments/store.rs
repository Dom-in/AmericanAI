//! Rows in `attachments` and files in `<data folder>/attachments`.

use super::content::{AttachmentKind, MAX_WAITING_BYTES, MAX_WAITING_FILES, Refusal};
use super::{Attachment, AttachmentId, AttachmentTarget};
use aai_core::id::{AccountId, MessageId};
use aai_core::{CoreError, CoreResult};
use aai_security::UserId;
use aai_storage::sqlx::{self, Row, Sqlite, SqlitePool, Transaction, sqlite::SqliteRow};
use aai_storage::{StorageError, parse_ts, ts};
use std::collections::HashSet;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::Mutex;

pub const ATTACHMENTS_DIR_NAME: &str = "attachments";
/// A file that was picked but never sent is dropped after this long.
const STAGED_KEPT_HOURS: i64 = 24;
/// How often that is checked while the app runs.
pub(super) const CLEAN_UNSENT_EVERY: std::time::Duration = std::time::Duration::from_secs(60 * 60);

const SELECT: &str = "SELECT id, target_kind, target_id, name, kind, media_type, size_bytes, added_by, created_at FROM attachments";

/// A row plus what callers outside this module do not need to see.
#[derive(Debug, Clone)]
pub(super) struct Stored {
    pub attachment: Attachment,
    pub target: Option<AttachmentTarget>,
    pub added_by: String,
}

#[derive(Clone)]
pub struct AttachmentStore {
    pool: SqlitePool,
    dir: PathBuf,
    /// Held while a file exists without its row (adding) and while files
    /// without rows are removed, so the second never sees the first.
    files: Arc<Mutex<()>>,
}

impl AttachmentStore {
    pub(crate) fn new(pool: SqlitePool, dir: PathBuf) -> Self {
        Self {
            pool,
            dir,
            files: Arc::default(),
        }
    }

    /// Only ever built from an id, never from a name.
    fn path(&self, id: AttachmentId) -> PathBuf {
        self.dir.join(id.to_string())
    }

    pub(super) async fn add(
        &self,
        attachment: &Attachment,
        bytes: &[u8],
        by: UserId,
    ) -> CoreResult<Option<Refusal>> {
        let _guard = self.files.lock().await;
        self.drop_stale().await?;
        let (waiting, waiting_bytes): (i64, i64) = sqlx::query_as(
            "SELECT COUNT(*), COALESCE(SUM(size_bytes), 0) FROM attachments
             WHERE target_kind IS NULL AND added_by = ?",
        )
        .bind(by.to_string())
        .fetch_one(&self.pool)
        .await
        .map_err(StorageError::from)?;
        if waiting as usize >= MAX_WAITING_FILES
            || waiting_bytes as u64 + attachment.size_bytes > MAX_WAITING_BYTES as u64
        {
            return Ok(Some(Refusal::TooManyWaiting {
                limit_files: MAX_WAITING_FILES,
                limit_bytes: MAX_WAITING_BYTES,
            }));
        }
        tokio::fs::create_dir_all(&self.dir)
            .await
            .map_err(|e| file_error("create", &self.dir, &e))?;
        let path = self.path(attachment.id);
        // Not flushed file by file: a half-written file has no row (the row
        // comes after it) and the next sweep removes it.
        tokio::fs::write(&path, bytes)
            .await
            .map_err(|e| file_error("write", &path, &e))?;
        sqlx::query(
            "INSERT INTO attachments (id, name, kind, media_type, size_bytes, added_by, created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(attachment.id.to_string())
        .bind(&attachment.name)
        .bind(attachment.kind.as_str())
        .bind(&attachment.media_type)
        .bind(attachment.size_bytes as i64)
        .bind(by.to_string())
        .bind(ts(attachment.created_at))
        .execute(&self.pool)
        .await
        .map_err(StorageError::from)?;
        Ok(None)
    }

    pub(super) async fn get(&self, id: AttachmentId) -> CoreResult<Stored> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!("{SELECT} WHERE id = ?")))
            .bind(id.to_string())
            .fetch_optional(&self.pool)
            .await
            .map_err(StorageError::from)?
            .ok_or_else(|| CoreError::not_found("attachment", id))?;
        Ok(stored_from(&row)?)
    }

    /// The bytes, or `None` when the file is gone from the disk.
    pub(super) async fn bytes(&self, id: AttachmentId) -> CoreResult<Option<Vec<u8>>> {
        let path = self.path(id);
        match tokio::fs::read(&path).await {
            Ok(bytes) => Ok(Some(bytes)),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
            Err(e) => Err(file_error("read", &path, &e)),
        }
    }

    /// The files on the messages of a conversation that go to the model, in
    /// message order: all but voice recordings.
    pub(super) async fn of_conversation(&self, conversation: &str) -> CoreResult<Vec<Stored>> {
        let mut all = self.all_of_conversation(conversation).await?;
        all.retain(|s| s.attachment.kind != AttachmentKind::Voice);
        Ok(all)
    }

    /// Every file on the messages of a conversation, in message order.
    pub(super) async fn all_of_conversation(&self, conversation: &str) -> CoreResult<Vec<Stored>> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "{SELECT} WHERE target_kind = 'conversation_message'
               AND target_id IN (SELECT id FROM conversation_messages WHERE conversation_id = ?)
             ORDER BY target_id, position"
        )))
        .bind(conversation)
        .fetch_all(&self.pool)
        .await
        .map_err(StorageError::from)?;
        Ok(rows
            .iter()
            .map(stored_from)
            .collect::<Result<_, StorageError>>()?)
    }

    /// The recordings on the messages of a direct conversation with an employee.
    pub(super) async fn voice_of_channel(&self, channel: &str) -> CoreResult<Vec<Stored>> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "{SELECT} WHERE target_kind = 'employee_message' AND kind = 'voice'
               AND target_id IN (SELECT id FROM comms_messages WHERE channel_id = ?)
             ORDER BY target_id"
        )))
        .bind(channel)
        .fetch_all(&self.pool)
        .await
        .map_err(StorageError::from)?;
        Ok(rows
            .iter()
            .map(stored_from)
            .collect::<Result<_, StorageError>>()?)
    }

    /// Give a recording to an employee message that is already stored and has none.
    pub(super) async fn link_voice(
        &self,
        id: AttachmentId,
        message: MessageId,
        by: UserId,
    ) -> CoreResult<bool> {
        Ok(sqlx::query(
            "UPDATE attachments SET target_kind = 'employee_message', target_id = ?1
             WHERE id = ?2 AND kind = 'voice' AND target_kind IS NULL AND added_by = ?3
               AND NOT EXISTS (SELECT 1 FROM attachments
                               WHERE target_kind = 'employee_message' AND target_id = ?1)",
        )
        .bind(message.to_string())
        .bind(id.to_string())
        .bind(by.to_string())
        .execute(&self.pool)
        .await
        .map_err(StorageError::from)?
        .rows_affected()
            == 1)
    }

    /// The recording on a message to an employee, if it has one.
    pub(crate) async fn voice_of_message(
        &self,
        message: MessageId,
    ) -> CoreResult<Vec<AttachmentId>> {
        let found: Vec<(String,)> = sqlx::query_as(
            "SELECT id FROM attachments
             WHERE target_kind = 'employee_message' AND target_id = ? AND kind = 'voice'",
        )
        .bind(message.to_string())
        .fetch_all(&self.pool)
        .await
        .map_err(StorageError::from)?;
        Ok(found.iter().filter_map(|(id,)| id.parse().ok()).collect())
    }

    /// Delete a recording, sent or not.
    pub(super) async fn remove_voice(&self, id: AttachmentId) -> CoreResult<()> {
        sqlx::query("DELETE FROM attachments WHERE id = ? AND kind = 'voice'")
            .bind(id.to_string())
            .execute(&self.pool)
            .await
            .map_err(StorageError::from)?;
        self.delete_files([id]).await
    }

    /// Remove a file that was not sent yet. `false` when there is none.
    pub(super) async fn remove_staged(&self, id: AttachmentId, by: UserId) -> CoreResult<bool> {
        let gone = sqlx::query(
            "DELETE FROM attachments WHERE id = ? AND target_kind IS NULL AND added_by = ?",
        )
        .bind(id.to_string())
        .bind(by.to_string())
        .execute(&self.pool)
        .await
        .map_err(StorageError::from)?
        .rows_affected()
            > 0;
        if gone {
            self.delete_files([id]).await?;
        }
        Ok(gone)
    }

    /// Give staged files to the message or task that is being written, in
    /// the same transaction. Fails, and so undoes the write, unless every
    /// one of them is `by`'s and still unsent.
    pub(crate) async fn link(
        tx: &mut Transaction<'static, Sqlite>,
        ids: &[AttachmentId],
        target: &AttachmentTarget,
        by: UserId,
    ) -> Result<(), StorageError> {
        let (kind, target_id) = target.columns();
        for (position, id) in ids.iter().enumerate() {
            let linked = sqlx::query(
                "UPDATE attachments SET target_kind = ?, target_id = ?, position = ?
                 WHERE id = ? AND target_kind IS NULL AND added_by = ?",
            )
            .bind(kind)
            .bind(&target_id)
            .bind(position as i64)
            .bind(id.to_string())
            .bind(by.to_string())
            .execute(&mut **tx)
            .await?
            .rows_affected();
            if linked != 1 {
                return Err(StorageError::Corrupt(format!(
                    "attachment {id} is not waiting to be sent"
                )));
            }
        }
        Ok(())
    }

    /// Which of `ids` `account` was never sent.
    pub(super) async fn never_sent_to(
        &self,
        account: AccountId,
        ids: &[AttachmentId],
    ) -> CoreResult<usize> {
        let sent: HashSet<String> = sqlx::query_as::<_, (String,)>(
            "SELECT attachment_id FROM attachment_recipients WHERE account_id = ?",
        )
        .bind(account.to_string())
        .fetch_all(&self.pool)
        .await
        .map_err(StorageError::from)?
        .into_iter()
        .map(|(id,)| id)
        .collect();
        Ok(ids
            .iter()
            .filter(|id| !sent.contains(&id.to_string()))
            .count())
    }

    pub(super) async fn record_sent(
        &self,
        account: AccountId,
        ids: &[AttachmentId],
    ) -> CoreResult<()> {
        for id in ids {
            sqlx::query(
                "INSERT OR IGNORE INTO attachment_recipients (attachment_id, account_id, first_sent_at)
                 VALUES (?, ?, ?)",
            )
            .bind(id.to_string())
            .bind(account.to_string())
            .bind(ts(aai_core::now()))
            .execute(&self.pool)
            .await
            .map_err(StorageError::from)?;
        }
        Ok(())
    }

    pub(super) async fn exists(&self, id: AttachmentId) -> bool {
        tokio::fs::try_exists(self.path(id)).await.unwrap_or(false)
    }

    /// Delete the files of rows that were just removed, and nothing else.
    pub(super) async fn delete_files(
        &self,
        ids: impl IntoIterator<Item = AttachmentId>,
    ) -> CoreResult<()> {
        for id in ids {
            let path = self.path(id);
            match tokio::fs::remove_file(&path).await {
                Ok(()) => {}
                Err(e) if e.kind() == ErrorKind::NotFound => {}
                Err(e) => return Err(file_error("delete", &path, &e)),
            }
        }
        Ok(())
    }

    /// For the start of the app. Drops files picked long ago and never sent
    /// and creates the folder: a backup leaves out folders that do not exist.
    pub(super) async fn prepare(&self) -> CoreResult<()> {
        tokio::fs::create_dir_all(&self.dir)
            .await
            .map_err(|e| file_error("create", &self.dir, &e))?;
        self.clean_unsent().await.map(|_| ())
    }

    /// Drop rows and files picked long ago and never sent. Returns how many.
    pub(super) async fn clean_unsent(&self) -> CoreResult<usize> {
        let _guard = self.files.lock().await;
        self.drop_stale().await
    }

    /// [`Self::clean_unsent`] for a caller that holds the lock.
    async fn drop_stale(&self) -> CoreResult<usize> {
        let before = aai_core::now() - chrono::Duration::hours(STAGED_KEPT_HOURS);
        let stale: Vec<(String,)> = sqlx::query_as(
            "DELETE FROM attachments WHERE target_kind IS NULL AND created_at < ? RETURNING id",
        )
        .bind(ts(before))
        .fetch_all(&self.pool)
        .await
        .map_err(StorageError::from)?;
        let ids: Vec<AttachmentId> = stale.iter().filter_map(|(id,)| id.parse().ok()).collect();
        self.delete_files(ids).await?;
        Ok(stale.len())
    }

    /// Delete the files no row refers to. Returns how many went. Only touches
    /// files this store named. Not for a data folder that still holds what a
    /// restore replaced: there the files may belong to that older database.
    pub async fn sweep(&self) -> CoreResult<usize> {
        let _guard = self.files.lock().await;
        let mut entries = tokio::fs::read_dir(&self.dir)
            .await
            .map_err(|e| file_error("list", &self.dir, &e))?;
        let known: HashSet<String> = sqlx::query_as::<_, (String,)>("SELECT id FROM attachments")
            .fetch_all(&self.pool)
            .await
            .map_err(StorageError::from)?
            .into_iter()
            .map(|(id,)| id)
            .collect();
        let mut removed = 0;
        while let Some(entry) = entries
            .next_entry()
            .await
            .map_err(|e| file_error("list", &self.dir, &e))?
        {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.parse::<AttachmentId>().is_err() || known.contains(&name) {
                continue;
            }
            match tokio::fs::remove_file(entry.path()).await {
                Ok(()) => removed += 1,
                Err(e) if e.kind() == ErrorKind::NotFound => {}
                // Open elsewhere, for example: the next sweep tries again.
                Err(e) => {
                    tracing::warn!(error = %e, path = %entry.path().display(), "a deleted attachment's file could not be removed yet");
                }
            }
        }
        Ok(removed)
    }

    /// How many attachments there are and how many bytes they take.
    pub async fn usage(&self) -> CoreResult<(u64, u64)> {
        let (count, bytes): (i64, i64) =
            sqlx::query_as("SELECT COUNT(*), COALESCE(SUM(size_bytes), 0) FROM attachments")
                .fetch_one(&self.pool)
                .await
                .map_err(StorageError::from)?;
        Ok((count as u64, bytes as u64))
    }
}

fn file_error(what: &str, path: &Path, e: &std::io::Error) -> CoreError {
    CoreError::Storage(format!("could not {what} {}: {e}", path.display()))
}

fn stored_from(r: &SqliteRow) -> Result<Stored, StorageError> {
    let corrupt = |what: &str, v: &str| StorageError::Corrupt(format!("attachment {what} {v}"));
    let id: String = r.get("id");
    let kind: String = r.get("kind");
    let target = match (
        r.get::<Option<String>, _>("target_kind"),
        r.get::<Option<String>, _>("target_id"),
    ) {
        (Some(kind), Some(id)) => Some(
            AttachmentTarget::from_columns(&kind, &id).ok_or_else(|| corrupt("target", &kind))?,
        ),
        _ => None,
    };
    Ok(Stored {
        attachment: Attachment {
            id: id.parse().map_err(|_| corrupt("id", &id))?,
            name: r.get("name"),
            kind: AttachmentKind::parse(&kind).ok_or_else(|| corrupt("kind", &kind))?,
            media_type: r.get("media_type"),
            size_bytes: r.get::<i64, _>("size_bytes") as u64,
            created_at: parse_ts(r.get("created_at"))?,
        },
        target,
        added_by: r.get("added_by"),
    })
}
