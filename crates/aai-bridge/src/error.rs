//! Error type of the Bridge.

use crate::grants::Capability;
use aai_core::CoreError;
use aai_core::id::DeviceId;
use aai_storage::StorageError;
use thiserror::Error;

/// Why a pairing attempt failed. Deliberately coarse on the wire: the peer is
/// only ever told "pairing failed", the precise reason goes to the audit log.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum PairingFailure {
    #[error("unknown pairing code")]
    UnknownCode,
    #[error("pairing code expired")]
    Expired,
    #[error("pairing code already used")]
    AlreadyUsed,
    #[error("pairing proof did not verify")]
    BadProof,
    #[error("too many failed pairing attempts")]
    RateLimited,
    #[error("malformed pairing ticket")]
    MalformedTicket,
    #[error("device id or key already registered")]
    DeviceConflict,
}

#[derive(Debug, Error)]
pub enum BridgeError {
    #[error(transparent)]
    Storage(#[from] StorageError),
    #[error("transport error: {0}")]
    Transport(String),
    #[error("timed out: {0}")]
    Timeout(&'static str),
    #[error("protocol violation: {0}")]
    Protocol(String),
    #[error("frame of {size} bytes exceeds the limit of {max} bytes")]
    FrameTooLarge { size: usize, max: usize },
    #[error("secure handshake failed: {0}")]
    Handshake(String),
    #[error("the peer's public key is not the pinned key")]
    PeerKeyMismatch,
    #[error(
        "no common protocol version (ours {ours_min}..={ours_max}, theirs {theirs_min}..={theirs_max})"
    )]
    VersionMismatch {
        ours_min: u16,
        ours_max: u16,
        theirs_min: u16,
        theirs_max: u16,
    },
    #[error("pairing failed: {0}")]
    Pairing(#[from] PairingFailure),
    #[error("device is not paired")]
    UnknownDevice,
    #[error("device has been revoked")]
    Revoked,
    #[error("session rejected by peer: {0}")]
    Rejected(String),
    #[error("capability not granted: {0}")]
    NotGranted(Capability),
    #[error("refused by peer: {0}")]
    Refused(String),
    #[error("device {0} is offline")]
    Offline(DeviceId),
    /// The owner's emergency stop is engaged on this hub: nothing is
    /// dispatched to devices and no remote model is called until it is released.
    #[error("the emergency stop is engaged")]
    Halted,
    #[error("{entity} not found: {id}")]
    NotFound { entity: &'static str, id: String },
    #[error("conflict: {0}")]
    Conflict(String),
    #[error("invalid input: {0}")]
    Invalid(String),
    #[error("path rejected: {0}")]
    PathRejected(String),
    #[error("file transfer failed: {0}")]
    Transfer(String),
    #[error("key store error: {0}")]
    KeyStore(String),
    #[error("io error: {0}")]
    Io(String),
    #[error("internal error: {0}")]
    Internal(String),
    #[error("session closed")]
    Closed,
}

impl BridgeError {
    pub(crate) fn not_found(entity: &'static str, id: impl ToString) -> Self {
        Self::NotFound {
            entity,
            id: id.to_string(),
        }
    }
}

impl From<sqlx::Error> for BridgeError {
    fn from(e: sqlx::Error) -> Self {
        Self::Storage(StorageError::Sqlx(e))
    }
}

impl From<serde_json::Error> for BridgeError {
    fn from(e: serde_json::Error) -> Self {
        Self::Protocol(format!("malformed message: {e}"))
    }
}

impl From<std::io::Error> for BridgeError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e.to_string())
    }
}

impl From<BridgeError> for CoreError {
    fn from(e: BridgeError) -> Self {
        match e {
            BridgeError::Storage(s) => s.into(),
            BridgeError::NotFound { entity, id } => CoreError::NotFound { entity, id },
            BridgeError::Conflict(m) => CoreError::Conflict(m),
            BridgeError::Invalid(m) | BridgeError::PathRejected(m) => CoreError::Invalid(m),
            e @ (BridgeError::NotGranted(_)
            | BridgeError::Refused(_)
            | BridgeError::Revoked
            | BridgeError::UnknownDevice
            | BridgeError::Pairing(_)
            | BridgeError::PeerKeyMismatch
            | BridgeError::Rejected(_)
            | BridgeError::Halted) => CoreError::PermissionDenied(e.to_string()),
            other => CoreError::Internal(other.to_string()),
        }
    }
}

pub type BridgeResult<T> = Result<T, BridgeError>;
