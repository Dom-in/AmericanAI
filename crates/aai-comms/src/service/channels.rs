//! Channel lifecycle and membership.

use super::{CommsEvent, CommsService, parse_id, parse_opt_ts};
use crate::channel::{Channel, ChannelFilter, ChannelKind, ChannelMember, NewChannel};
use crate::error::{CommsError, CommsResult};
use crate::guard::GuardConfig;
use crate::participant::Participant;
use aai_core::id::{ChannelId, CompanyId, TaskId};
use aai_storage::{parse_ts, ts};
use sqlx::Row;
use sqlx::sqlite::SqliteRow;

const COLS: &str = "c.id, c.company_id, c.kind, c.scope_id, c.name, c.topic, c.guard, c.created_by, c.created_at, c.archived_at";
const MAX_NAME_CHARS: usize = 120;
const MAX_TOPIC_CHARS: usize = 500;

/// Everything needed to insert a channel row.
struct ChannelSeed<'a> {
    company_id: Option<CompanyId>,
    kind: ChannelKind,
    direct_key: Option<String>,
    name: &'a str,
    topic: &'a str,
    created_by: Participant,
    members: &'a [Participant],
}

impl CommsService {
    /// The private channel between two participants, created on first use.
    /// The pair is unordered: `(a, b)` and `(b, a)` are the same channel.
    pub async fn direct_channel(&self, a: Participant, b: Participant) -> CommsResult<Channel> {
        if a == b {
            return Err(CommsError::invalid(
                "a direct channel needs two different participants",
            ));
        }
        if a == Participant::System || b == Participant::System {
            return Err(CommsError::invalid(
                "the system does not hold direct conversations",
            ));
        }
        let (first, second) = if a.key() <= b.key() { (a, b) } else { (b, a) };
        let key = format!("{}|{}", first.key(), second.key());
        let _guard = self.lock().await;
        if let Some(existing) = self.channel_where("c.direct_key = ?", &key).await? {
            return Ok(existing);
        }
        let seed = ChannelSeed {
            company_id: None,
            kind: ChannelKind::Direct,
            direct_key: Some(key),
            name: "Direct message",
            topic: "",
            created_by: a,
            members: &[first, second],
        };
        self.insert_channel(seed).await
    }

    /// The discussion channel of a task, created on first use.
    ///
    /// Compatibility path for callers that do not have the company at hand:
    /// the company is looked up (directory, then the shared `tasks` table) and
    /// recorded. Prefer [`Self::task_channel_for`] when the company is known.
    pub async fn task_channel(&self, task: TaskId) -> CommsResult<Channel> {
        self.task_channel_in(task, None).await
    }

    /// The discussion channel of a task of `company`, created on first use
    /// with that company recorded.
    pub async fn task_channel_for(&self, task: TaskId, company: CompanyId) -> CommsResult<Channel> {
        self.task_channel_in(task, Some(company)).await
    }

    /// The discussion channel of a task, created on first use.
    ///
    /// The company recorded is `company`, or, when `None`, the task's company
    /// as the directory / `tasks` table know it. A company that contradicts the
    /// task's known company, or the company an existing discussion already
    /// records, is refused. An existing discussion recorded without a company
    /// gets it recorded now.
    pub async fn task_channel_in(
        &self,
        task: TaskId,
        company: Option<CompanyId>,
    ) -> CommsResult<Channel> {
        let known = self.task_company(task).await?;
        let company = match (company, known) {
            (Some(given), Some(known)) if given != known => {
                return Err(CommsError::PermissionDenied(format!(
                    "task {task} does not belong to company {given}"
                )));
            }
            (given, known) => given.or(known),
        };
        let _guard = self.lock().await;
        if let Some(existing) = self.find_task_channel(task).await? {
            return match (existing.company_id, company) {
                (Some(recorded), Some(given)) if recorded != given => {
                    Err(CommsError::PermissionDenied(format!(
                        "the discussion of task {task} belongs to another company"
                    )))
                }
                (None, Some(given)) => {
                    sqlx::query(
                        "UPDATE comms_channels SET company_id = ? WHERE id = ? AND company_id IS NULL",
                    )
                    .bind(given.to_string())
                    .bind(existing.id.to_string())
                    .execute(self.pool())
                    .await?;
                    self.channel_updated(existing.id).await
                }
                _ => Ok(existing),
            };
        }
        let seed = ChannelSeed {
            company_id: company,
            kind: ChannelKind::Task(task),
            direct_key: None,
            name: "Task discussion",
            topic: "",
            created_by: Participant::System,
            members: &[],
        };
        self.insert_channel(seed).await
    }

    /// The task's discussion channel if anyone has ever used it.
    pub async fn find_task_channel(&self, task: TaskId) -> CommsResult<Option<Channel>> {
        self.channel_where("c.kind = 'task' AND c.scope_id = ?", &task.to_string())
            .await
    }

    /// The company's announcements channel, created on first use.
    pub async fn announcements_channel(&self, company: CompanyId) -> CommsResult<Channel> {
        let _guard = self.lock().await;
        if let Some(existing) = self
            .channel_where(
                "c.kind = 'announcements' AND c.company_id = ?",
                &company.to_string(),
            )
            .await?
        {
            return Ok(existing);
        }
        let seed = ChannelSeed {
            company_id: Some(company),
            kind: ChannelKind::Announcements,
            direct_key: None,
            name: "Announcements",
            topic: "Company-wide announcements",
            created_by: Participant::System,
            members: &[Participant::Owner],
        };
        self.insert_channel(seed).await
    }

    /// Create a team, department or project channel. The creator becomes a
    /// member; a department channel also receives the department's current
    /// members from the directory.
    pub async fn create_channel(&self, new: NewChannel) -> CommsResult<Channel> {
        let name = validate_name(&new.name)?;
        let topic = validate_topic(&new.topic)?;
        let mut members = vec![new.created_by];
        members.extend(new.members.iter().copied());
        match new.kind {
            ChannelKind::Team | ChannelKind::Project(_) => {}
            ChannelKind::Department(department) => {
                members.extend(
                    self.directory()
                        .department_members(department)
                        .await?
                        .into_iter()
                        .map(Participant::Employee),
                );
            }
            ChannelKind::Direct => {
                return Err(CommsError::invalid(
                    "use direct_channel to open a direct conversation",
                ));
            }
            ChannelKind::Task(_) => {
                return Err(CommsError::invalid(
                    "use task_channel to open a task discussion",
                ));
            }
            ChannelKind::Announcements => {
                return Err(CommsError::invalid(
                    "use announcements_channel for company announcements",
                ));
            }
        }
        members.retain(|m| *m != Participant::System);
        members.sort();
        members.dedup();
        let _guard = self.lock().await;
        let seed = ChannelSeed {
            company_id: new.company_id,
            kind: new.kind,
            direct_key: None,
            name: &name,
            topic: &topic,
            created_by: new.created_by,
            members: &members,
        };
        self.insert_channel(seed).await
    }

    /// Insert the channel and its initial members atomically. Callers hold the write lock.
    async fn insert_channel(&self, seed: ChannelSeed<'_>) -> CommsResult<Channel> {
        let id = ChannelId::new();
        let now = ts(self.now());
        let mut tx = self.pool().begin().await?;
        sqlx::query(
            "INSERT INTO comms_channels (id, company_id, kind, scope_id, direct_key, name, topic, created_by, created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(id.to_string())
        .bind(seed.company_id.map(|c| c.to_string()))
        .bind(seed.kind.tag())
        .bind(seed.kind.scope_id())
        .bind(seed.direct_key)
        .bind(seed.name)
        .bind(seed.topic)
        .bind(seed.created_by.key())
        .bind(&now)
        .execute(&mut *tx)
        .await?;
        for member in seed.members {
            sqlx::query("INSERT OR IGNORE INTO comms_members (channel_id, participant, joined_at) VALUES (?, ?, ?)")
                .bind(id.to_string())
                .bind(member.key())
                .bind(&now)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        let channel = self.channel(id).await?;
        self.emit(CommsEvent::ChannelCreated(channel.clone()));
        Ok(channel)
    }

    pub async fn get_channel(&self, id: ChannelId) -> CommsResult<Option<Channel>> {
        self.channel_where("c.id = ?", &id.to_string()).await
    }

    /// Like [`Self::get_channel`], but a missing channel is an error.
    pub async fn channel(&self, id: ChannelId) -> CommsResult<Channel> {
        self.get_channel(id)
            .await?
            .ok_or_else(|| CommsError::not_found("channel", id))
    }

    /// `condition` is always a constant from this module; the value is bound.
    async fn channel_where(
        &self,
        condition: &'static str,
        value: &str,
    ) -> CommsResult<Option<Channel>> {
        let sql = format!("SELECT {COLS} FROM comms_channels c WHERE {condition}");
        let row = sqlx::query(sqlx::AssertSqlSafe(sql))
            .bind(value)
            .fetch_optional(self.pool())
            .await?;
        row.as_ref().map(channel_from_row).transpose()
    }

    /// Channels matching the filter, oldest first.
    pub async fn list_channels(&self, filter: &ChannelFilter) -> CommsResult<Vec<Channel>> {
        let mut sql = format!("SELECT {COLS} FROM comms_channels c WHERE 1 = 1");
        if filter.company_id.is_some() {
            sql.push_str(" AND c.company_id = ?");
        }
        if filter.kind.is_some() {
            sql.push_str(" AND c.kind = ?");
        }
        if filter.member.is_some() {
            sql.push_str(" AND EXISTS (SELECT 1 FROM comms_members mb WHERE mb.channel_id = c.id AND mb.participant = ?)");
        }
        if !filter.include_archived {
            sql.push_str(" AND c.archived_at IS NULL");
        }
        sql.push_str(" ORDER BY c.created_at, c.id");
        let mut q = sqlx::query(sqlx::AssertSqlSafe(sql));
        if let Some(company) = filter.company_id {
            q = q.bind(company.to_string());
        }
        if let Some(kind) = filter.kind {
            q = q.bind(kind);
        }
        if let Some(member) = filter.member {
            q = q.bind(member.key());
        }
        let rows = q.fetch_all(self.pool()).await?;
        rows.iter().map(channel_from_row).collect()
    }

    pub async fn rename_channel(&self, id: ChannelId, name: &str) -> CommsResult<Channel> {
        let name = validate_name(name)?;
        let channel = self.channel(id).await?;
        if channel.kind == ChannelKind::Direct {
            return Err(CommsError::invalid("direct channels cannot be renamed"));
        }
        sqlx::query("UPDATE comms_channels SET name = ? WHERE id = ?")
            .bind(name)
            .bind(id.to_string())
            .execute(self.pool())
            .await?;
        self.channel_updated(id).await
    }

    pub async fn set_channel_topic(&self, id: ChannelId, topic: &str) -> CommsResult<Channel> {
        let topic = validate_topic(topic)?;
        self.channel(id).await?;
        sqlx::query("UPDATE comms_channels SET topic = ? WHERE id = ?")
            .bind(topic)
            .bind(id.to_string())
            .execute(self.pool())
            .await?;
        self.channel_updated(id).await
    }

    /// Archive a channel: it stays readable and searchable but accepts no new
    /// messages. Archiving twice is a no-op.
    pub async fn archive_channel(&self, id: ChannelId) -> CommsResult<Channel> {
        self.channel(id).await?;
        sqlx::query(
            "UPDATE comms_channels SET archived_at = COALESCE(archived_at, ?) WHERE id = ?",
        )
        .bind(ts(self.now()))
        .bind(id.to_string())
        .execute(self.pool())
        .await?;
        self.channel_updated(id).await
    }

    pub async fn unarchive_channel(&self, id: ChannelId) -> CommsResult<Channel> {
        self.channel(id).await?;
        sqlx::query("UPDATE comms_channels SET archived_at = NULL WHERE id = ?")
            .bind(id.to_string())
            .execute(self.pool())
            .await?;
        self.channel_updated(id).await
    }

    /// Override (or with `None`, reset to the service default) the chatter guard of one channel.
    pub async fn set_channel_guard(
        &self,
        id: ChannelId,
        guard: Option<GuardConfig>,
    ) -> CommsResult<Channel> {
        self.channel(id).await?;
        let json = guard.map(|g| serde_json::to_string(&g)).transpose()?;
        sqlx::query("UPDATE comms_channels SET guard = ? WHERE id = ?")
            .bind(json)
            .bind(id.to_string())
            .execute(self.pool())
            .await?;
        self.channel_updated(id).await
    }

    async fn channel_updated(&self, id: ChannelId) -> CommsResult<Channel> {
        let channel = self.channel(id).await?;
        self.emit(CommsEvent::ChannelUpdated(channel.clone()));
        Ok(channel)
    }

    // ---- membership -----------------------------------------------------

    /// Add a member. Returns `false` if they already were one. Direct channels
    /// are fixed at two members; the system is never a member (it has implicit access).
    pub async fn add_member(
        &self,
        channel: ChannelId,
        participant: Participant,
    ) -> CommsResult<bool> {
        let ch = self.channel(channel).await?;
        if ch.kind == ChannelKind::Direct {
            return Err(CommsError::invalid(
                "direct channels have exactly two members",
            ));
        }
        if participant == Participant::System {
            return Err(CommsError::invalid(
                "the system has implicit access and cannot be a member",
            ));
        }
        let r = sqlx::query("INSERT OR IGNORE INTO comms_members (channel_id, participant, joined_at) VALUES (?, ?, ?)")
            .bind(channel.to_string())
            .bind(participant.key())
            .bind(ts(self.now()))
            .execute(self.pool())
            .await?;
        Ok(r.rows_affected() > 0)
    }

    /// Remove a member along with their read state. Returns `false` if they were not one.
    pub async fn remove_member(
        &self,
        channel: ChannelId,
        participant: Participant,
    ) -> CommsResult<bool> {
        let ch = self.channel(channel).await?;
        if ch.kind == ChannelKind::Direct {
            return Err(CommsError::invalid(
                "direct channels have exactly two members",
            ));
        }
        let mut tx = self.pool().begin().await?;
        let r = sqlx::query("DELETE FROM comms_members WHERE channel_id = ? AND participant = ?")
            .bind(channel.to_string())
            .bind(participant.key())
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM comms_read_state WHERE channel_id = ? AND participant = ?")
            .bind(channel.to_string())
            .bind(participant.key())
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(r.rows_affected() > 0)
    }

    /// Explicit members, in joining order.
    pub async fn members(&self, channel: ChannelId) -> CommsResult<Vec<ChannelMember>> {
        self.channel(channel).await?;
        let rows = sqlx::query("SELECT participant, joined_at FROM comms_members WHERE channel_id = ? ORDER BY joined_at, participant")
            .bind(channel.to_string())
            .fetch_all(self.pool())
            .await?;
        rows.iter()
            .map(|r| {
                Ok(ChannelMember {
                    participant: Participant::from_key(r.get("participant"))?,
                    joined_at: parse_ts(r.get("joined_at"))?,
                })
            })
            .collect()
    }

    /// Whether the participant is an explicit member (implicit owner/system access is not membership).
    pub async fn is_member(
        &self,
        channel: ChannelId,
        participant: Participant,
    ) -> CommsResult<bool> {
        let row =
            sqlx::query("SELECT 1 FROM comms_members WHERE channel_id = ? AND participant = ?")
                .bind(channel.to_string())
                .bind(participant.key())
                .fetch_optional(self.pool())
                .await?;
        Ok(row.is_some())
    }

    /// Add department members the directory knows about that the channel is
    /// missing. Returns how many were added. Nobody is removed: people who left
    /// a department keep history access until removed explicitly.
    pub async fn sync_department_members(&self, channel: ChannelId) -> CommsResult<u32> {
        let ch = self.channel(channel).await?;
        let ChannelKind::Department(department) = ch.kind else {
            return Err(CommsError::invalid(
                "only department channels can be synchronised with the directory",
            ));
        };
        let mut added = 0;
        for employee in self.directory().department_members(department).await? {
            if self
                .add_member(channel, Participant::Employee(employee))
                .await?
            {
                added += 1;
            }
        }
        Ok(added)
    }

    /// Delete every channel of a company with all messages, read state, inbox
    /// entries and summaries. For the application to call when a company is
    /// deleted; returns the number of channels removed.
    pub async fn delete_company_channels(&self, company: CompanyId) -> CommsResult<u64> {
        let r = sqlx::query("DELETE FROM comms_channels WHERE company_id = ?")
            .bind(company.to_string())
            .execute(self.pool())
            .await?;
        Ok(r.rows_affected())
    }
}

fn validate_name(name: &str) -> CommsResult<String> {
    let name = name.trim();
    if name.is_empty() {
        return Err(CommsError::invalid("channel name must not be empty"));
    }
    if name.chars().count() > MAX_NAME_CHARS {
        return Err(CommsError::invalid(format!(
            "channel name is longer than {MAX_NAME_CHARS} characters"
        )));
    }
    Ok(name.to_string())
}

fn validate_topic(topic: &str) -> CommsResult<String> {
    let topic = topic.trim();
    if topic.chars().count() > MAX_TOPIC_CHARS {
        return Err(CommsError::invalid(format!(
            "channel topic is longer than {MAX_TOPIC_CHARS} characters"
        )));
    }
    Ok(topic.to_string())
}

fn channel_from_row(r: &SqliteRow) -> CommsResult<Channel> {
    let id: String = r.get("id");
    let company: Option<String> = r.get("company_id");
    let kind: String = r.get("kind");
    let scope: Option<String> = r.get("scope_id");
    let guard: Option<String> = r.get("guard");
    Ok(Channel {
        id: parse_id("channel id", &id)?,
        company_id: company
            .as_deref()
            .map(|c| parse_id("company id", c))
            .transpose()?,
        kind: ChannelKind::from_parts(&kind, scope.as_deref())?,
        name: r.get("name"),
        topic: r.get("topic"),
        guard: guard.as_deref().map(serde_json::from_str).transpose()?,
        created_by: Participant::from_key(r.get("created_by"))?,
        created_at: parse_ts(r.get("created_at"))?,
        archived_at: parse_opt_ts(r.get("archived_at"))?,
    })
}
