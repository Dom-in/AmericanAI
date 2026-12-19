//! Discord's local RPC framing, written from Discord's RPC documentation
//! (docs.discord.com/developers/topics/rpc, "IPC").
//!
//! A frame is a 32-bit opcode, a 32-bit payload length, then that many bytes
//! of UTF-8 JSON. Both integers are little-endian (the byte order of the
//! documented example, `00 00 00 00 2D 00 00 00` for opcode 0, length 45).

use crate::activity::Activity;
use crate::error::{PresenceError, PresenceResult};
use serde_json::{Value, json};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// RPC version sent in the handshake.
pub const RPC_VERSION: u32 = 1;
/// Frames larger than this are refused rather than allocated. Discord's own
/// frames (READY, command replies) are a few kilobytes.
pub const MAX_FRAME_LEN: u32 = 64 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum Opcode {
    Handshake = 0,
    Frame = 1,
    Close = 2,
    Ping = 3,
    Pong = 4,
}

impl Opcode {
    pub fn from_u32(op: u32) -> Option<Opcode> {
        Some(match op {
            0 => Opcode::Handshake,
            1 => Opcode::Frame,
            2 => Opcode::Close,
            3 => Opcode::Ping,
            4 => Opcode::Pong,
            _ => return None,
        })
    }
}

/// Encode one frame.
pub fn encode_frame(op: Opcode, payload: &Value) -> Vec<u8> {
    let body = payload.to_string().into_bytes();
    let mut out = Vec::with_capacity(8 + body.len());
    out.extend_from_slice(&(op as u32).to_le_bytes());
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(&body);
    out
}

/// Write one frame and flush.
pub async fn write_frame<W: AsyncWrite + Unpin>(
    w: &mut W,
    op: Opcode,
    payload: &Value,
) -> PresenceResult<()> {
    w.write_all(&encode_frame(op, payload)).await?;
    w.flush().await?;
    Ok(())
}

/// Read one frame: the raw opcode and the parsed JSON payload (an empty
/// payload reads as `null`).
pub async fn read_frame<R: AsyncRead + Unpin>(r: &mut R) -> PresenceResult<(u32, Value)> {
    let mut header = [0u8; 8];
    r.read_exact(&mut header).await?;
    let op = u32::from_le_bytes([header[0], header[1], header[2], header[3]]);
    let len = u32::from_le_bytes([header[4], header[5], header[6], header[7]]);
    if len > MAX_FRAME_LEN {
        return Err(PresenceError::Protocol(format!(
            "frame of {len} bytes is over the {MAX_FRAME_LEN} byte limit"
        )));
    }
    let mut body = vec![0u8; len as usize];
    r.read_exact(&mut body).await?;
    if body.is_empty() {
        return Ok((op, Value::Null));
    }
    let value = serde_json::from_slice(&body)
        .map_err(|e| PresenceError::Protocol(format!("payload is not JSON: {e}")))?;
    Ok((op, value))
}

/// The handshake payload (opcode 0).
pub fn handshake(client_id: &str) -> Value {
    json!({ "v": RPC_VERSION, "client_id": client_id })
}

/// A `SET_ACTIVITY` command (opcode 1). `None` clears the presence: the
/// `activity` argument is left out.
pub fn set_activity(pid: u32, activity: Option<&Activity>, nonce: &str) -> Value {
    let mut args = json!({ "pid": pid });
    if let Some(activity) = activity {
        args["activity"] = serde_json::to_value(activity).unwrap_or(Value::Null);
    }
    json!({ "cmd": "SET_ACTIVITY", "args": args, "nonce": nonce })
}

/// What an incoming opcode-1 frame means to this client.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Incoming {
    /// `DISPATCH` with `evt: READY`: the handshake succeeded.
    Ready,
    /// `evt: ERROR`, with the nonce of the command it answers, if any.
    Error {
        nonce: Option<String>,
        code: i64,
        message: String,
    },
    /// A reply to one of our commands.
    Reply { nonce: String },
    /// Anything else (other events).
    Other,
}

pub fn classify(payload: &Value) -> Incoming {
    let evt = payload.get("evt").and_then(Value::as_str);
    let nonce = payload
        .get("nonce")
        .and_then(Value::as_str)
        .map(str::to_owned);
    match evt {
        Some("READY") => Incoming::Ready,
        Some("ERROR") => {
            let data = payload.get("data");
            Incoming::Error {
                nonce,
                code: data
                    .and_then(|d| d.get("code"))
                    .and_then(Value::as_i64)
                    .unwrap_or(0),
                message: data
                    .and_then(|d| d.get("message"))
                    .and_then(Value::as_str)
                    .unwrap_or("unknown error")
                    .to_owned(),
            }
        }
        _ => match nonce {
            Some(nonce) => Incoming::Reply { nonce },
            None => Incoming::Other,
        },
    }
}

/// The code and message of an opcode-2 (close) payload.
pub fn close_reason(payload: &Value) -> (i64, String) {
    (
        payload.get("code").and_then(Value::as_i64).unwrap_or(0),
        payload
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("connection closed")
            .to_owned(),
    )
}
