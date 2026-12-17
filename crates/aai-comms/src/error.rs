//! Error type of the communication platform.

use crate::participant::Participant;
use aai_core::CoreError;
use aai_core::id::ChannelId;
use aai_storage::StorageError;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum CommsError {
    #[error("{entity} not found: {id}")]
    NotFound { entity: &'static str, id: String },

    #[error("invalid input: {0}")]
    Invalid(String),

    /// The participant is not a member of the channel and the channel is not open to them.
    #[error("{participant} is not a member of channel {channel}")]
    NotAMember {
        participant: Participant,
        channel: ChannelId,
    },

    #[error("permission denied: {0}")]
    PermissionDenied(String),

    #[error("channel {0} is archived")]
    ChannelArchived(ChannelId),

    /// The chatter guard rejected the message: too many messages from this author in this channel.
    #[error(
        "rate limited: at most {max_messages} messages per {window_secs}s per author in this channel"
    )]
    RateLimited { max_messages: u32, window_secs: u64 },

    /// The chatter guard rejected the message: the same author just posted the same content.
    #[error(
        "duplicate message suppressed: identical content was posted within the last {window_secs}s"
    )]
    DuplicateMessage { window_secs: u64 },

    /// The application's [`crate::Directory`] implementation failed.
    #[error("directory lookup failed: {0}")]
    Directory(String),

    /// The application's [`crate::Summariser`] implementation failed.
    #[error("summariser failed: {0}")]
    Summariser(String),

    #[error(transparent)]
    Storage(#[from] StorageError),
}

impl CommsError {
    pub fn not_found(entity: &'static str, id: impl ToString) -> Self {
        Self::NotFound {
            entity,
            id: id.to_string(),
        }
    }

    pub fn invalid(msg: impl Into<String>) -> Self {
        Self::Invalid(msg.into())
    }

    pub(crate) fn corrupt(what: impl Into<String>) -> Self {
        Self::Storage(StorageError::Corrupt(what.into()))
    }
}

impl From<sqlx::Error> for CommsError {
    fn from(e: sqlx::Error) -> Self {
        Self::Storage(StorageError::Sqlx(e))
    }
}

impl From<serde_json::Error> for CommsError {
    fn from(e: serde_json::Error) -> Self {
        Self::Storage(StorageError::Json(e))
    }
}

impl From<CommsError> for CoreError {
    fn from(e: CommsError) -> Self {
        match e {
            CommsError::NotFound { entity, id } => CoreError::NotFound { entity, id },
            CommsError::Invalid(m) => CoreError::Invalid(m),
            CommsError::NotAMember { .. } | CommsError::PermissionDenied(_) => {
                CoreError::PermissionDenied(e.to_string())
            }
            CommsError::ChannelArchived(_)
            | CommsError::RateLimited { .. }
            | CommsError::DuplicateMessage { .. } => CoreError::Conflict(e.to_string()),
            CommsError::Directory(_) | CommsError::Summariser(_) => {
                CoreError::Internal(e.to_string())
            }
            CommsError::Storage(s) => s.into(),
        }
    }
}

pub type CommsResult<T> = Result<T, CommsError>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_to_core_error_codes() {
        let channel = ChannelId::new();
        let cases: Vec<(CommsError, &str)> = vec![
            (CommsError::not_found("message", "m1"), "not_found"),
            (CommsError::invalid("bad"), "invalid"),
            (
                CommsError::NotAMember {
                    participant: Participant::Owner,
                    channel,
                },
                "permission_denied",
            ),
            (
                CommsError::PermissionDenied("no".into()),
                "permission_denied",
            ),
            (CommsError::ChannelArchived(channel), "conflict"),
            (
                CommsError::RateLimited {
                    max_messages: 3,
                    window_secs: 60,
                },
                "conflict",
            ),
            (CommsError::DuplicateMessage { window_secs: 30 }, "conflict"),
            (CommsError::Directory("down".into()), "internal"),
            (CommsError::Summariser("down".into()), "internal"),
            (CommsError::corrupt("row"), "storage"),
        ];
        for (error, code) in cases {
            let text = error.to_string();
            let core: CoreError = error.into();
            assert_eq!(core.code(), code, "{text}");
        }
        let core: CoreError = CommsError::not_found("channel", channel).into();
        assert!(
            matches!(core, CoreError::NotFound { entity: "channel", id } if id == channel.to_string())
        );
    }
}
