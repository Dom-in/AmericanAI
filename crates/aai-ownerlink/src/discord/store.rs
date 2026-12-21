//! Persistence of the Discord bot (migration 0110). Constants with bound
//! parameters only. The token is never here.

use crate::error::LinkResult;
use crate::model::ChannelKind;
use crate::store::redeem_code;
use aai_storage::{parse_ts, ts};
use chrono::{DateTime, Utc};
use serde::Serialize;
use sqlx::sqlite::SqliteRow;
use sqlx::{Row, SqlitePool};

/// What Discord said about the bot at set-up.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Bot {
    pub application_id: String,
    pub bot_user_id: String,
    pub name: String,
    /// Anyone may add it to their server.
    pub is_public: bool,
}

/// An account the bot listens to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Person {
    pub user_id: String,
    pub label: String,
    /// `None` until this account sent the pairing code.
    pub paired_at: Option<DateTime<Utc>>,
    #[serde(skip)]
    pub sender_hash: String,
    #[serde(skip)]
    pub dm_channel_id: Option<String>,
    #[serde(skip)]
    pub talking_to: Option<String>,
}

/// A server channel where the bot may be mentioned.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Channel {
    pub channel_id: String,
    pub guild_id: String,
    pub name: String,
    /// Answers are written into the channel, for everyone who can read it.
    pub details: bool,
}

/// A message to an employee that came from Discord and waits for an answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ask {
    pub message_id: String,
    pub employee_id: String,
    pub user_id: String,
    pub channel_id: Option<String>,
    pub told: Option<String>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone)]
pub(crate) struct Outgoing {
    pub id: i64,
    pub nonce: String,
    pub channel_id: String,
    pub body: String,
    pub silent: bool,
}

/// Where the newest message acted on is remembered.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Conversation<'a> {
    Direct(&'a str),
    Channel(&'a str),
}

#[derive(Clone)]
pub(crate) struct DiscordStore {
    pool: SqlitePool,
}

fn person(r: &SqliteRow) -> LinkResult<Person> {
    let paired: Option<String> = r.try_get("paired_at")?;
    Ok(Person {
        user_id: r.try_get("user_id")?,
        label: r.try_get("label")?,
        paired_at: paired.map(|s| parse_ts(&s)).transpose()?,
        sender_hash: r.try_get("sender_hash")?,
        dm_channel_id: r.try_get("dm_channel_id")?,
        talking_to: r.try_get("talking_to")?,
    })
}

fn channel(r: &SqliteRow) -> LinkResult<Channel> {
    Ok(Channel {
        channel_id: r.try_get("channel_id")?,
        guild_id: r.try_get("guild_id")?,
        name: r.try_get("name")?,
        details: r.try_get("details")?,
    })
}

fn ask(r: &SqliteRow) -> LinkResult<Ask> {
    Ok(Ask {
        message_id: r.try_get("message_id")?,
        employee_id: r.try_get("employee_id")?,
        user_id: r.try_get("user_id")?,
        channel_id: r.try_get("channel_id")?,
        told: r.try_get("told")?,
        created_at: parse_ts(r.try_get("created_at")?)?,
    })
}

impl DiscordStore {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    /// Run statements without parameters in one transaction.
    async fn all_of(&self, statements: &[&'static str]) -> LinkResult<()> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        for q in statements {
            sqlx::query(*q).execute(&mut *tx).await?;
        }
        tx.commit().await?;
        Ok(())
    }

    // ---- the bot ---------------------------------------------------------

    pub async fn bot(&self) -> LinkResult<Option<Bot>> {
        let row = sqlx::query(
            "SELECT application_id, bot_user_id, name, is_public FROM discord_bot WHERE id = 1",
        )
        .fetch_optional(&self.pool)
        .await?;
        row.map(|r| {
            Ok(Bot {
                application_id: r.try_get("application_id")?,
                bot_user_id: r.try_get("bot_user_id")?,
                name: r.try_get("name")?,
                is_public: r.try_get("is_public")?,
            })
        })
        .transpose()
    }

    /// Another token: everybody pairs again, and the channels are chosen
    /// again, since the new bot may not be in them.
    pub async fn forget_bot(&self) -> LinkResult<()> {
        self.all_of(&[
            "DELETE FROM discord_asks",
            "DELETE FROM discord_outbox",
            "DELETE FROM discord_channels",
            "DELETE FROM discord_bot",
            "UPDATE discord_people SET paired_at = NULL, dm_channel_id = NULL, talking_to = NULL",
        ])
        .await
    }

    /// Turned off: nothing stays but the events.
    pub async fn purge(&self) -> LinkResult<()> {
        self.forget_bot().await?;
        self.all_of(&["DELETE FROM discord_people"]).await
    }

    pub async fn set_bot(&self, b: &Bot) -> LinkResult<()> {
        sqlx::query(
            "INSERT OR REPLACE INTO discord_bot (id, application_id, bot_user_id, name, is_public) VALUES (1, ?, ?, ?, ?)",
        )
        .bind(&b.application_id)
        .bind(&b.bot_user_id)
        .bind(&b.name)
        .bind(b.is_public)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    // ---- people ----------------------------------------------------------

    pub async fn people(&self) -> LinkResult<Vec<Person>> {
        let rows = sqlx::query("SELECT * FROM discord_people ORDER BY added_at, user_id")
            .fetch_all(&self.pool)
            .await?;
        rows.iter().map(person).collect()
    }

    pub async fn person(&self, user_id: &str) -> LinkResult<Option<Person>> {
        let row = sqlx::query("SELECT * FROM discord_people WHERE user_id = ?")
            .bind(user_id)
            .fetch_optional(&self.pool)
            .await?;
        row.as_ref().map(person).transpose()
    }

    pub async fn add_person(
        &self,
        user_id: &str,
        label: &str,
        sender_hash: &str,
        now: DateTime<Utc>,
    ) -> LinkResult<bool> {
        let done = sqlx::query(
            "INSERT OR IGNORE INTO discord_people (user_id, label, added_at, sender_hash) VALUES (?, ?, ?, ?)",
        )
        .bind(user_id)
        .bind(label)
        .bind(ts(now))
        .bind(sender_hash)
        .execute(&self.pool)
        .await?;
        Ok(done.rows_affected() == 1)
    }

    /// Digests are salted per set-up, so a new set-up writes them again.
    pub async fn set_sender_hash(&self, user_id: &str, hash: &str) -> LinkResult<()> {
        sqlx::query("UPDATE discord_people SET sender_hash = ? WHERE user_id = ?")
            .bind(hash)
            .bind(user_id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Forget an account, what is on its way to it and what it asked.
    pub async fn remove_person(&self, user_id: &str) -> LinkResult<bool> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        for q in [
            "DELETE FROM discord_outbox WHERE channel_id IN (SELECT dm_channel_id FROM discord_people WHERE user_id = ?)",
            "DELETE FROM discord_asks WHERE user_id = ?",
        ] {
            sqlx::query(q).bind(user_id).execute(&mut *tx).await?;
        }
        let done = sqlx::query("DELETE FROM discord_people WHERE user_id = ?")
            .bind(user_id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(done.rows_affected() == 1)
    }

    /// Use up the code and pair the account, in one transaction.
    pub async fn pair(
        &self,
        candidate_hash: &str,
        user_id: &str,
        dm_channel_id: &str,
        message_id: i64,
        now: DateTime<Utc>,
    ) -> LinkResult<bool> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        if !redeem_code(&mut tx, ChannelKind::Discord, candidate_hash, now).await? {
            return Ok(false);
        }
        let done = sqlx::query(
            "UPDATE discord_people SET paired_at = ?, dm_channel_id = ?, last_message_id = MAX(last_message_id, ?) WHERE user_id = ?",
        )
        .bind(ts(now))
        .bind(dm_channel_id)
        .bind(message_id)
        .bind(user_id)
        .execute(&mut *tx)
        .await?;
        if done.rows_affected() != 1 {
            return Ok(false);
        }
        tx.commit().await?;
        Ok(true)
    }

    pub async fn set_talking_to(&self, user_id: &str, employee: &str) -> LinkResult<()> {
        sqlx::query("UPDATE discord_people SET talking_to = ? WHERE user_id = ?")
            .bind(employee)
            .bind(user_id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    // ---- approvals -------------------------------------------------------

    /// The account that may decide approvals becomes the link's one paired
    /// sender, as on Telegram. Codes and messages for an earlier one go.
    pub async fn set_approver(
        &self,
        person: &Person,
        dm_channel_id: &str,
        now: DateTime<Utc>,
    ) -> LinkResult<bool> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        for q in [
            "DELETE FROM owner_link_tokens WHERE channel = 'discord'",
            "DELETE FROM owner_link_outbox WHERE channel = 'discord'",
        ] {
            sqlx::query(q).execute(&mut *tx).await?;
        }
        let done = sqlx::query(
            "UPDATE owner_link_channels SET sender_chat_id = ?, sender_user_id = ?, sender_hash = ?, paired_at = ?, updated_at = ? WHERE channel = 'discord' AND enabled = 1",
        )
        .bind(dm_channel_id)
        .bind(&person.user_id)
        .bind(&person.sender_hash)
        .bind(ts(now))
        .bind(ts(now))
        .execute(&mut *tx)
        .await?;
        if done.rows_affected() != 1 {
            return Ok(false);
        }
        tx.commit().await?;
        Ok(true)
    }

    /// Nobody decides approvals from Discord: every code dies at once.
    pub async fn clear_approver(&self, now: DateTime<Utc>) -> LinkResult<()> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        for q in [
            "DELETE FROM owner_link_tokens WHERE channel = 'discord'",
            "DELETE FROM owner_link_outbox WHERE channel = 'discord'",
        ] {
            sqlx::query(q).execute(&mut *tx).await?;
        }
        sqlx::query(
            "UPDATE owner_link_channels SET sender_chat_id = NULL, sender_user_id = NULL, sender_hash = NULL, paired_at = NULL, updated_at = ? WHERE channel = 'discord'",
        )
        .bind(ts(now))
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Take a message for handling: true once, and only for an id newer than
    /// every one taken before in the same conversation.
    pub async fn claim(&self, at: Conversation<'_>, message_id: i64) -> LinkResult<bool> {
        let (sql, key) = match at {
            Conversation::Direct(user) => (
                "UPDATE discord_people SET last_message_id = ? WHERE user_id = ? AND last_message_id < ?",
                user,
            ),
            Conversation::Channel(channel) => (
                "UPDATE discord_channels SET last_message_id = ? WHERE channel_id = ? AND last_message_id < ?",
                channel,
            ),
        };
        let done = sqlx::query(sql)
            .bind(message_id)
            .bind(key)
            .bind(message_id)
            .execute(&self.pool)
            .await?;
        Ok(done.rows_affected() == 1)
    }

    // ---- channels --------------------------------------------------------

    pub async fn channels(&self) -> LinkResult<Vec<Channel>> {
        let rows = sqlx::query("SELECT * FROM discord_channels ORDER BY added_at, channel_id")
            .fetch_all(&self.pool)
            .await?;
        rows.iter().map(channel).collect()
    }

    pub async fn channel(&self, channel_id: &str) -> LinkResult<Option<Channel>> {
        let row = sqlx::query("SELECT * FROM discord_channels WHERE channel_id = ?")
            .bind(channel_id)
            .fetch_optional(&self.pool)
            .await?;
        row.as_ref().map(channel).transpose()
    }

    pub async fn add_channel(&self, c: &Channel, now: DateTime<Utc>) -> LinkResult<bool> {
        let done = sqlx::query(
            "INSERT OR IGNORE INTO discord_channels (channel_id, guild_id, name, details, added_at) VALUES (?, ?, ?, ?, ?)",
        )
        .bind(&c.channel_id)
        .bind(&c.guild_id)
        .bind(&c.name)
        .bind(c.details)
        .bind(ts(now))
        .execute(&self.pool)
        .await?;
        Ok(done.rows_affected() == 1)
    }

    /// Closing a channel again also drops what was meant for it.
    pub async fn set_details(&self, channel_id: &str, details: bool) -> LinkResult<bool> {
        let done = sqlx::query("UPDATE discord_channels SET details = ? WHERE channel_id = ?")
            .bind(details)
            .bind(channel_id)
            .execute(&self.pool)
            .await?;
        if !details {
            self.drop_unsent(channel_id).await?;
        }
        Ok(done.rows_affected() == 1)
    }

    async fn drop_unsent(&self, channel_id: &str) -> LinkResult<()> {
        sqlx::query("DELETE FROM discord_outbox WHERE channel_id = ?")
            .bind(channel_id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// With what was meant for it and what was asked in it.
    pub async fn remove_channel(&self, channel_id: &str) -> LinkResult<bool> {
        sqlx::query("DELETE FROM discord_asks WHERE channel_id = ?")
            .bind(channel_id)
            .execute(&self.pool)
            .await?;
        let done = sqlx::query("DELETE FROM discord_channels WHERE channel_id = ?")
            .bind(channel_id)
            .execute(&self.pool)
            .await?;
        self.drop_unsent(channel_id).await?;
        Ok(done.rows_affected() == 1)
    }

    // ---- outbox ----------------------------------------------------------

    pub async fn enqueue(
        &self,
        channel_id: &str,
        body: &str,
        silent: bool,
        nonce: &str,
        now: DateTime<Utc>,
    ) -> LinkResult<()> {
        sqlx::query(
            "INSERT INTO discord_outbox (nonce, channel_id, body, silent, created_at) VALUES (?, ?, ?, ?, ?)",
        )
        .bind(nonce)
        .bind(channel_id)
        .bind(body)
        .bind(silent)
        .bind(ts(now))
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn next_unsent(&self) -> LinkResult<Option<Outgoing>> {
        let row = sqlx::query(
            "SELECT id, nonce, channel_id, body, silent FROM discord_outbox ORDER BY id LIMIT 1",
        )
        .fetch_optional(&self.pool)
        .await?;
        row.map(|r| {
            Ok(Outgoing {
                id: r.try_get("id")?,
                nonce: r.try_get("nonce")?,
                channel_id: r.try_get("channel_id")?,
                body: r.try_get("body")?,
                silent: r.try_get("silent")?,
            })
        })
        .transpose()
    }

    pub async fn count_unsent(&self) -> LinkResult<i64> {
        Ok(sqlx::query_scalar("SELECT COUNT(*) FROM discord_outbox")
            .fetch_one(&self.pool)
            .await?)
    }

    /// Sent or given up: the text is not kept.
    pub async fn delete_outgoing(&self, id: i64) -> LinkResult<()> {
        sqlx::query("DELETE FROM discord_outbox WHERE id = ?")
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn bump_attempt(&self, id: i64) -> LinkResult<i64> {
        let attempts: Option<i64> = sqlx::query_scalar(
            "UPDATE discord_outbox SET attempts = attempts + 1 WHERE id = ? RETURNING attempts",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(attempts.unwrap_or(0))
    }

    /// Answers nobody waits for any more.
    pub async fn drop_older(&self, before: DateTime<Utc>) -> LinkResult<()> {
        for q in [
            "DELETE FROM discord_outbox WHERE created_at < ?",
            "DELETE FROM discord_asks WHERE created_at < ?",
        ] {
            sqlx::query(q).bind(ts(before)).execute(&self.pool).await?;
        }
        Ok(())
    }

    // ---- asks ------------------------------------------------------------

    pub async fn add_ask(&self, a: &Ask) -> LinkResult<()> {
        sqlx::query(
            "INSERT OR IGNORE INTO discord_asks (message_id, employee_id, user_id, channel_id, created_at) VALUES (?, ?, ?, ?, ?)",
        )
        .bind(&a.message_id)
        .bind(&a.employee_id)
        .bind(&a.user_id)
        .bind(a.channel_id.as_deref())
        .bind(ts(a.created_at))
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn asks(&self) -> LinkResult<Vec<Ask>> {
        let rows = sqlx::query("SELECT * FROM discord_asks ORDER BY created_at, message_id")
            .fetch_all(&self.pool)
            .await?;
        rows.iter().map(ask).collect()
    }

    pub async fn set_told(&self, message_id: &str, told: &str) -> LinkResult<()> {
        sqlx::query("UPDATE discord_asks SET told = ? WHERE message_id = ?")
            .bind(told)
            .bind(message_id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// True once: whoever closes it sends the answer.
    pub async fn close_ask(&self, message_id: &str) -> LinkResult<bool> {
        let done = sqlx::query("DELETE FROM discord_asks WHERE message_id = ?")
            .bind(message_id)
            .execute(&self.pool)
            .await?;
        Ok(done.rows_affected() == 1)
    }
}
