//! The wire protocol: typed, versioned messages.
//!
//! One message is one transport frame holding one JSON object tagged by
//! `type`. JSON is used because inference and task payloads are opaque JSON
//! supplied by the application and must pass through untouched; binary file
//! chunks travel base64-encoded.
//!
//! Version negotiation: `Hello` carries the inclusive range the node speaks,
//! the hub answers with the highest version both support or rejects. Unknown
//! message types are a protocol violation and end the session; new message
//! types therefore require a version bump.

use crate::error::{BridgeError, BridgeResult};
use crate::resources::ResourceSnapshot;
use aai_core::id::{DeviceId, TaskId};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fmt;
use uuid::Uuid;

/// Lowest protocol version this build speaks.
pub const PROTOCOL_MIN: u16 = 1;
/// Highest protocol version this build speaks.
///
/// Version 2 adds [`Message::Halt`]. A session that negotiated version 1 is
/// never sent it; the hub stops such a node with per-lease revocations and
/// inference cancellations instead, which version 1 already has.
///
/// Version 3 adds [`Message::HaltAck`]: the node confirms the stop. Without
/// it the hub can only say that it sent one.
///
/// Version 4 adds [`Message::ModelsRequest`]: the hub asks for the model list
/// when its owner has just allowed the node to serve models.
pub const PROTOCOL_MAX: u16 = 4;
/// First protocol version with [`Message::Halt`].
pub const HALT_VERSION: u16 = 2;
/// First protocol version with [`Message::HaltAck`].
pub const HALT_ACK_VERSION: u16 = 3;
/// First protocol version with [`Message::ModelsRequest`].
pub const MODELS_REQUEST_VERSION: u16 = 4;
/// Largest frame either side accepts. Larger payloads must be chunked.
pub const MAX_FRAME_BYTES: usize = 1024 * 1024;
/// Raw bytes per file chunk (before base64).
pub const FILE_CHUNK_BYTES: usize = 48 * 1024;

/// Highest version in both ranges, if any.
pub fn negotiate(ours: (u16, u16), theirs: (u16, u16)) -> Option<u16> {
    let low = ours.0.max(theirs.0);
    let high = ours.1.min(theirs.1);
    (low <= high).then_some(high)
}

/// Identifies one grant of one task to one device.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct LeaseId(pub Uuid);

impl LeaseId {
    pub fn new() -> Self {
        Self(Uuid::now_v7())
    }
}

impl Default for LeaseId {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Display for LeaseId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl std::str::FromStr for LeaseId {
    type Err = uuid::Error;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Uuid::parse_str(s).map(Self)
    }
}

/// What a task (or an inference request) needs from the machine that runs it.
/// All fields are conjunctive; an unknown value on the node never satisfies a
/// requirement (a node with unknown VRAM is not eligible for a VRAM minimum).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Requirements {
    /// Opaque toolchain names the node must list as installed.
    #[serde(default)]
    pub toolchains: Vec<String>,
    /// Model id (the `id` field of an advertised descriptor) the node must serve.
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub min_available_memory_bytes: Option<u64>,
    #[serde(default)]
    pub min_vram_bytes: Option<u64>,
    #[serde(default)]
    pub min_available_disk_bytes: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PairingRequest {
    /// Public identifier of the pairing code (not secret).
    pub code_id: String,
    /// Hex HMAC-SHA-256 proving knowledge of the code, bound to this channel.
    pub proof: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Hello {
    pub min_version: u16,
    pub max_version: u16,
    pub device_id: DeviceId,
    pub device_name: String,
    #[serde(default)]
    pub pairing: Option<PairingRequest>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HelloAck {
    pub version: u16,
    pub device_id: DeviceId,
    pub device_name: String,
    pub session_id: Uuid,
    pub heartbeat_interval_ms: u64,
    pub heartbeat_timeout_ms: u64,
    /// Present when the `Hello` carried a pairing request: the hub's proof that
    /// it, too, knows the code on this very channel.
    #[serde(default)]
    pub pairing_confirm: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RejectReason {
    VersionMismatch,
    UnknownDevice,
    Revoked,
    PairingFailed,
    IdentityMismatch,
    Malformed,
}

/// Why a session is being closed deliberately.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CloseReason {
    Revoked,
    Replaced,
    /// The other end goes away and may be back: leases go on until they run
    /// out.
    Shutdown,
    /// The owner switched the Bridge off there. Nothing may go on for it.
    SwitchedOff,
    Timeout,
    ProtocolError,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RevokeReason {
    /// The lease ran out without renewal.
    Expired,
    /// A newer lease exists, or the hub does not know this lease.
    Superseded,
    /// The task was cancelled on the hub.
    Cancelled,
    /// The hub operator took the task away from this device.
    Reassigned,
    /// The device was revoked or lost the `run_tasks` grant.
    NotAuthorised,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LeaseOffer {
    pub lease_id: LeaseId,
    pub task_id: TaskId,
    /// Monotonic per task. Everything the node says about the task carries it.
    pub fencing_token: u64,
    /// Renewal window. `None`: the lease does not expire by time (policy `wait`).
    pub ttl_ms: Option<u64>,
    pub requirements: Requirements,
    /// Opaque task description supplied by the hub application.
    pub payload: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HeldLeaseInfo {
    pub lease_id: LeaseId,
    pub task_id: TaskId,
    pub fencing_token: u64,
}

/// Task states use the A2A 1.0 vocabulary so a gateway can be added later.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum TaskOutcomeStatus {
    Completed,
    Failed,
    Canceled,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TaskOutcome {
    pub status: TaskOutcomeStatus,
    /// Opaque result (evidence, artefact references, usage) for the application.
    #[serde(default)]
    pub payload: Value,
    #[serde(default)]
    pub error: Option<String>,
}

impl TaskOutcome {
    pub fn completed(payload: Value) -> Self {
        Self {
            status: TaskOutcomeStatus::Completed,
            payload,
            error: None,
        }
    }

    pub fn failed(error: impl Into<String>) -> Self {
        Self {
            status: TaskOutcomeStatus::Failed,
            payload: Value::Null,
            error: Some(error.into()),
        }
    }

    pub fn canceled() -> Self {
        Self {
            status: TaskOutcomeStatus::Canceled,
            payload: Value::Null,
            error: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TaskUpdate {
    /// Free-form state, e.g. `WORKING`, `INPUT_REQUIRED`.
    Status {
        state: String,
    },
    Progress {
        fraction: f32,
        message: Option<String>,
    },
    Log {
        level: String,
        line: String,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Message {
    // --- session ---
    Hello(Hello),
    HelloAck(HelloAck),
    Reject {
        reason: RejectReason,
        detail: String,
    },
    Goodbye {
        reason: CloseReason,
    },
    /// Hub -> node (version 2 and later): the owner engaged the emergency
    /// stop. The node stops every task it runs for this hub, gives the leases
    /// back, and stops serving and requesting inference on this session. The
    /// session itself stays up, so the hub can say more once the stop is
    /// released. A node never sends it.
    Halt {
        reason: String,
    },
    /// Node -> hub (version 3 and later): the answer to each [`Message::Halt`],
    /// sent once all work for the hub has been told to stop.
    HaltAck,
    /// Node -> hub. Lists the leases the node holds; the hub renews the valid ones.
    Heartbeat {
        seq: u64,
        leases: Vec<LeaseId>,
    },
    HeartbeatAck {
        seq: u64,
        renewed: Vec<LeaseId>,
        revoked: Vec<LeaseId>,
    },
    /// A one-way message was not processed because the capability is not granted.
    Refused {
        what: String,
        capability: crate::grants::Capability,
    },

    // --- leased tasks ---
    /// Node -> hub after every (re)connect: everything the node believes it holds.
    Reconcile {
        held: Vec<HeldLeaseInfo>,
    },
    ReconcileAck {
        confirmed: Vec<LeaseId>,
        revoked: Vec<LeaseId>,
    },
    LeaseOffer(LeaseOffer),
    LeaseAccept {
        lease_id: LeaseId,
    },
    LeaseDecline {
        lease_id: LeaseId,
        reason: String,
    },
    /// Node -> hub: the node gives a lease back (it expired locally, or the executor is gone).
    LeaseRelease {
        lease_id: LeaseId,
        reason: String,
    },
    /// Hub -> node: stop working on this lease now.
    LeaseRevoke {
        lease_id: LeaseId,
        reason: RevokeReason,
    },
    TaskEvent {
        lease_id: LeaseId,
        fencing_token: u64,
        seq: u64,
        update: TaskUpdate,
    },
    TaskResult {
        lease_id: LeaseId,
        task_id: TaskId,
        fencing_token: u64,
        outcome: TaskOutcome,
    },
    /// `accepted: false` means the fencing token was not current: the result
    /// was discarded and the node must drop the lease.
    ResultAck {
        lease_id: LeaseId,
        accepted: bool,
        reason: Option<String>,
    },

    // --- inference (either direction, grant-checked by the receiver) ---
    InferenceRequest {
        request_id: Uuid,
        model: String,
        payload: Value,
    },
    InferenceChunk {
        request_id: Uuid,
        seq: u64,
        payload: Value,
    },
    InferenceEnd {
        request_id: Uuid,
        response: Option<Value>,
        usage: Option<Value>,
        error: Option<String>,
    },
    InferenceCancel {
        request_id: Uuid,
    },
    /// Node -> hub: the complete current list of served models (opaque descriptors).
    ModelsAdvertise {
        models: Vec<Value>,
    },
    /// Hub -> node (version 4 and later): send your model list now. A node
    /// that does not grant `serve_inference` does not answer.
    ModelsRequest,

    // --- resources and logs ---
    ResourceReport {
        snapshot: Box<ResourceSnapshot>,
    },
    LogRequest {
        request_id: Uuid,
        max_lines: u32,
    },
    LogResponse {
        request_id: Uuid,
        lines: Vec<String>,
        error: Option<String>,
    },

    // --- file transfer (either direction, grant-checked by the receiver) ---
    FileOffer {
        transfer_id: Uuid,
        path: String,
        size: u64,
        sha256: String,
        overwrite: bool,
    },
    /// Receiver -> sender: send from this offset (non-zero when resuming).
    FileAccept {
        transfer_id: Uuid,
        resume_offset: u64,
    },
    FileChunk {
        transfer_id: Uuid,
        offset: u64,
        #[serde(with = "base64_bytes")]
        data: Vec<u8>,
    },
    FileEnd {
        transfer_id: Uuid,
    },
    FileDone {
        transfer_id: Uuid,
        ok: bool,
        error: Option<String>,
    },
}

impl Message {
    pub fn encode(&self) -> BridgeResult<Vec<u8>> {
        let bytes = serde_json::to_vec(self)?;
        if bytes.len() > MAX_FRAME_BYTES {
            return Err(BridgeError::FrameTooLarge {
                size: bytes.len(),
                max: MAX_FRAME_BYTES,
            });
        }
        Ok(bytes)
    }

    pub fn decode(frame: &[u8]) -> BridgeResult<Self> {
        if frame.len() > MAX_FRAME_BYTES {
            return Err(BridgeError::FrameTooLarge {
                size: frame.len(),
                max: MAX_FRAME_BYTES,
            });
        }
        Ok(serde_json::from_slice(frame)?)
    }

    /// Message type name for logs and audit records (never the payload).
    pub fn name(&self) -> &'static str {
        match self {
            Self::Hello(_) => "hello",
            Self::HelloAck(_) => "hello_ack",
            Self::Reject { .. } => "reject",
            Self::Goodbye { .. } => "goodbye",
            Self::Halt { .. } => "halt",
            Self::HaltAck => "halt_ack",
            Self::Heartbeat { .. } => "heartbeat",
            Self::HeartbeatAck { .. } => "heartbeat_ack",
            Self::Refused { .. } => "refused",
            Self::Reconcile { .. } => "reconcile",
            Self::ReconcileAck { .. } => "reconcile_ack",
            Self::LeaseOffer(_) => "lease_offer",
            Self::LeaseAccept { .. } => "lease_accept",
            Self::LeaseDecline { .. } => "lease_decline",
            Self::LeaseRelease { .. } => "lease_release",
            Self::LeaseRevoke { .. } => "lease_revoke",
            Self::TaskEvent { .. } => "task_event",
            Self::TaskResult { .. } => "task_result",
            Self::ResultAck { .. } => "result_ack",
            Self::InferenceRequest { .. } => "inference_request",
            Self::InferenceChunk { .. } => "inference_chunk",
            Self::InferenceEnd { .. } => "inference_end",
            Self::InferenceCancel { .. } => "inference_cancel",
            Self::ModelsAdvertise { .. } => "models_advertise",
            Self::ModelsRequest => "models_request",
            Self::ResourceReport { .. } => "resource_report",
            Self::LogRequest { .. } => "log_request",
            Self::LogResponse { .. } => "log_response",
            Self::FileOffer { .. } => "file_offer",
            Self::FileAccept { .. } => "file_accept",
            Self::FileChunk { .. } => "file_chunk",
            Self::FileEnd { .. } => "file_end",
            Self::FileDone { .. } => "file_done",
        }
    }
}

mod base64_bytes {
    use data_encoding::BASE64;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(bytes: &[u8], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&BASE64.encode(bytes))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
        let text = String::deserialize(d)?;
        BASE64
            .decode(text.as_bytes())
            .map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_negotiation_picks_the_highest_common_version() {
        assert_eq!(negotiate((1, 3), (2, 5)), Some(3));
        assert_eq!(negotiate((1, 1), (1, 1)), Some(1));
        assert_eq!(negotiate((1, 2), (3, 4)), None);
        assert_eq!(negotiate((3, 4), (1, 2)), None);
    }

    #[test]
    fn messages_roundtrip_and_are_tagged() {
        let m = Message::FileChunk {
            transfer_id: Uuid::now_v7(),
            offset: 7,
            data: vec![0, 255, 1, 2],
        };
        let bytes = m.encode().unwrap();
        let v: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(v["type"], "file_chunk");
        assert_eq!(v["data"], "AP8BAg==");
        assert_eq!(Message::decode(&bytes).unwrap(), m);
    }

    #[test]
    fn unknown_types_garbage_and_oversized_frames_are_rejected() {
        assert!(Message::decode(br#"{"type":"run_shell","cmd":"whoami"}"#).is_err());
        assert!(Message::decode(b"\xff\xfe not json").is_err());
        assert!(matches!(
            Message::decode(&vec![b' '; MAX_FRAME_BYTES + 1]),
            Err(BridgeError::FrameTooLarge { .. })
        ));
        let big = Message::ModelsAdvertise {
            models: vec![Value::String("x".repeat(MAX_FRAME_BYTES))],
        };
        assert!(matches!(
            big.encode(),
            Err(BridgeError::FrameTooLarge { .. })
        ));
    }

    #[test]
    fn halt_roundtrips_and_is_tagged() {
        let m = Message::Halt {
            reason: "emergency stop".into(),
        };
        let bytes = m.encode().unwrap();
        let v: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(v["type"], "halt");
        assert_eq!(Message::decode(&bytes).unwrap(), m);
        assert_eq!(m.name(), "halt");
        const { assert!(HALT_VERSION < HALT_ACK_VERSION && HALT_ACK_VERSION <= PROTOCOL_MAX) };
        assert_eq!(negotiate((PROTOCOL_MIN, PROTOCOL_MAX), (1, 1)), Some(1));
    }

    #[test]
    fn a_full_file_chunk_fits_in_a_frame() {
        let m = Message::FileChunk {
            transfer_id: Uuid::now_v7(),
            offset: u64::MAX,
            data: vec![0xAB; FILE_CHUNK_BYTES],
        };
        assert!(m.encode().unwrap().len() < MAX_FRAME_BYTES);
    }
}
