//! The write path of posting: preparing, guarding and storing a message.

use super::*;

impl CommsService {
    /// Validate everything that does not depend on write ordering.
    pub(super) async fn prepare(&self, new: NewMessage) -> CommsResult<Prepared> {
        let channel = self.channel(new.channel_id).await?;
        if channel.is_archived() {
            return Err(CommsError::ChannelArchived(channel.id));
        }
        self.ensure_can_post(&channel, new.author).await?;
        check_authorship(&new)?;

        let body = self.normalise_body(&new.body, &new.payload)?;
        if new.attachments.len() > self.config().max_attachments {
            return Err(CommsError::invalid(format!(
                "at most {} attachments per message",
                self.config().max_attachments
            )));
        }
        if let Some(bad) = new
            .attachments
            .iter()
            .find(|a| a.name.trim().is_empty() || a.location.trim().is_empty())
        {
            return Err(CommsError::invalid(format!(
                "attachment {:?} needs a name and a location",
                bad.name
            )));
        }

        let mut references = new.references;
        dedup_keep_order(&mut references.mentions);
        dedup_keep_order(&mut references.tasks);
        dedup_keep_order(&mut references.messages);

        let thread_root = match new.reply_to {
            Some(target) => Some(self.resolve_thread_root(&channel, target).await?),
            None => None,
        };
        let recipients = self
            .inbox_recipients(&channel, new.author, &new.payload, &references)
            .await?;
        // A dropped mention is not stored either: the message only names
        // people who can read it.
        references
            .mentions
            .retain(|e| !recipients.dropped.iter().any(|d| d.employee == *e));

        Ok(Prepared {
            id: MessageId::new(),
            author: new.author,
            kind: new.payload.kind(),
            body,
            payload_json: serde_json::to_string(&new.payload.data()?)?,
            thread_root,
            refs_json: serde_json::to_string(&references)?,
            attachments_json: serde_json::to_string(&new.attachments)?,
            inbox: recipients.inbox,
            joiners: recipients.joiners,
            dropped: recipients.dropped,
            channel,
        })
    }

    /// Trim the body and, for structured messages posted without prose, use
    /// the payload headline so every message is readable and searchable.
    pub(super) fn normalise_body(
        &self,
        body: &str,
        payload: &MessagePayload,
    ) -> CommsResult<String> {
        let trimmed = body.trim();
        let body = if trimmed.is_empty() {
            payload.headline().unwrap_or_default()
        } else {
            trimmed.to_string()
        };
        if body.trim().is_empty() {
            return Err(CommsError::invalid("message body must not be empty"));
        }
        let max = self.config().max_body_chars;
        if body.chars().count() > max {
            return Err(CommsError::invalid(format!(
                "message body is longer than {max} characters"
            )));
        }
        Ok(body)
    }

    /// A reply always attaches to the top-level message of its thread.
    pub(super) async fn resolve_thread_root(
        &self,
        channel: &Channel,
        target: MessageId,
    ) -> CommsResult<MessageId> {
        let row = sqlx::query("SELECT channel_id, thread_root FROM comms_messages WHERE id = ? AND deleted_at IS NULL")
            .bind(target.to_string())
            .fetch_optional(self.pool())
            .await?
            .ok_or_else(|| CommsError::not_found("message", target))?;
        let target_channel: String = row.get("channel_id");
        if target_channel != channel.id.to_string() {
            return Err(CommsError::invalid(
                "a reply must be posted in the channel of the message it answers",
            ));
        }
        match row.get::<Option<String>, _>("thread_root") {
            Some(root) => parse_id("thread root", &root),
            None => Ok(target),
        }
    }

    /// The chatter guard. Callers hold the write lock so the check and the
    /// insert cannot interleave with another post.
    pub(super) async fn check_guard(&self, p: &Prepared) -> CommsResult<()> {
        if p.author == Participant::Owner {
            return Ok(());
        }
        let guard: GuardConfig = p.channel.guard.unwrap_or(self.config().guard);
        let now = self.now();
        if guard.max_messages > 0 && guard.window_secs > 0 {
            let since = now - secs(guard.window_secs);
            let (recent,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM comms_messages WHERE channel_id = ? AND author = ? AND created_at > ?")
                .bind(p.channel.id.to_string())
                .bind(p.author.key())
                .bind(ts(since))
                .fetch_one(self.pool())
                .await?;
            if recent >= i64::from(guard.max_messages) {
                return Err(CommsError::RateLimited {
                    max_messages: guard.max_messages,
                    window_secs: guard.window_secs,
                });
            }
        }
        if guard.duplicate_window_secs > 0 {
            let since = now - secs(guard.duplicate_window_secs);
            let duplicate = sqlx::query(
                "SELECT 1 FROM comms_messages
                 WHERE channel_id = ? AND author = ? AND kind = ? AND body = ? AND payload = ? AND thread_root IS ?
                   AND deleted_at IS NULL AND created_at > ? LIMIT 1",
            )
            .bind(p.channel.id.to_string())
            .bind(p.author.key())
            .bind(p.kind.as_str())
            .bind(&p.body)
            .bind(&p.payload_json)
            .bind(p.thread_root.map(|r| r.to_string()))
            .bind(ts(since))
            .fetch_optional(self.pool())
            .await?;
            if duplicate.is_some() {
                return Err(CommsError::DuplicateMessage {
                    window_secs: guard.duplicate_window_secs,
                });
            }
        }
        Ok(())
    }

    /// Insert the message, its inbox entries and (for open task discussions)
    /// the memberships it implies, atomically.
    pub(super) async fn write_message(&self, p: &Prepared) -> CommsResult<Vec<NewInboxEntry>> {
        let now = ts(self.now());
        let channel_id = p.channel.id.to_string();
        let mut tx = aai_storage::begin_write(self.pool()).await?;
        if matches!(p.channel.kind, ChannelKind::Task(_)) {
            let joiners = std::iter::once(p.author).chain(p.inbox.iter().map(|(who, _)| *who));
            for who in joiners.filter(|w| *w != Participant::System) {
                sqlx::query("INSERT OR IGNORE INTO comms_members (channel_id, participant, joined_at) VALUES (?, ?, ?)")
                    .bind(&channel_id)
                    .bind(who.key())
                    .bind(&now)
                    .execute(&mut *tx)
                    .await?;
            }
        }
        for who in &p.joiners {
            sqlx::query("INSERT OR IGNORE INTO comms_members (channel_id, participant, joined_at) VALUES (?, ?, ?)")
                .bind(&channel_id)
                .bind(who.key())
                .bind(&now)
                .execute(&mut *tx)
                .await?;
        }
        sqlx::query(
            "INSERT INTO comms_messages (id, channel_id, author, kind, body, payload, thread_root, refs, attachments, created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(p.id.to_string())
        .bind(&channel_id)
        .bind(p.author.key())
        .bind(p.kind.as_str())
        .bind(&p.body)
        .bind(&p.payload_json)
        .bind(p.thread_root.map(|r| r.to_string()))
        .bind(&p.refs_json)
        .bind(&p.attachments_json)
        .bind(&now)
        .execute(&mut *tx)
        .await?;
        let mut entries = Vec::with_capacity(p.inbox.len());
        for (recipient, reason) in &p.inbox {
            let row = sqlx::query("INSERT INTO comms_inbox (recipient, reason, message_id, channel_id, created_at) VALUES (?, ?, ?, ?, ?) RETURNING id")
                .bind(recipient.key())
                .bind(reason.as_str())
                .bind(p.id.to_string())
                .bind(&channel_id)
                .bind(&now)
                .fetch_one(&mut *tx)
                .await?;
            entries.push(NewInboxEntry {
                id: row.get("id"),
                recipient: *recipient,
                reason: *reason,
            });
        }
        tx.commit().await?;
        Ok(entries)
    }
}

/// Structured messages that name their author must name the real one, so an
/// agent cannot escalate or decide in someone else's name. The system may
/// record such messages on behalf of others.
pub(super) fn check_authorship(new: &NewMessage) -> CommsResult<()> {
    if new.author == Participant::System {
        return Ok(());
    }
    let claimed = match &new.payload {
        MessagePayload::Escalation(e) => Some(Participant::Employee(e.from)),
        MessagePayload::ApprovalDecision(d) => Some(d.decided_by),
        MessagePayload::TaskAssignment(a) => Some(a.assigned_by),
        _ => None,
    };
    match claimed {
        Some(who) if who != new.author => Err(CommsError::PermissionDenied(format!(
            "{} cannot post a {} on behalf of {who}",
            new.author,
            new.payload.kind().as_str()
        ))),
        _ => Ok(()),
    }
}

pub(super) fn dedup_keep_order<T: PartialEq + Copy>(items: &mut Vec<T>) {
    let mut seen: Vec<T> = Vec::with_capacity(items.len());
    items.retain(|i| {
        let fresh = !seen.contains(i);
        if fresh {
            seen.push(*i);
        }
        fresh
    });
}
