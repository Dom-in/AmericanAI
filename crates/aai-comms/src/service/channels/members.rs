//! Channel membership.

use super::*;

impl CommsService {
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

    /// Remove a member along with their read state and what waits for them
    /// from this channel in their inbox. Returns `false` if they were not one.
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
        let mut tx = aai_storage::begin_write(self.pool()).await?;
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
        sqlx::query(
            "DELETE FROM comms_inbox WHERE channel_id = ? AND recipient = ? AND handled_at IS NULL",
        )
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
