//! Client for the open Agent Client Protocol (ACP, version 1,
//! <https://agentclientprotocol.com>): JSON-RPC, one message per line, over
//! the agent's stdin and stdout.
//!
//! One launch is one task, as for every other external agent: `initialize`,
//! `session/new` in the worktree, one `session/prompt`, then the agent is
//! shut down. The launch gate, the cleared environment, the killable process
//! tree and the review of the diff are the same as for any other CLI.
//!
//! **Permission requests** (`session/request_permission`) go to a
//! [`PermissionBroker`], which asks a person. Nothing in this crate ever
//! answers yes by itself: without a broker, on any doubt and on any error the
//! answer is no, and only a one-time permission is ever given. Asking is up
//! to the agent, though: ACP does not force it to ask, so these requests add
//! to the worktree, the launch approval and the review; they do not replace
//! them.
//!
//! No file-system or terminal service is offered to the agent, and such
//! requests are refused.

mod ask;
mod session;
mod tracker;
mod wire;

pub use ask::{PermissionAnswer, PermissionAsk, PermissionBroker};
pub(crate) use session::{AcpRun, run};
pub(crate) use wire::{Incoming, RpcError, parse_line};

/// The protocol version this client speaks.
pub const PROTOCOL_VERSION: u64 = 1;

/// Ids of our three requests; the parser reads the captured output with them.
pub(crate) const ID_INITIALIZE: u64 = 0;
pub(crate) const ID_NEW_SESSION: u64 = 1;
pub(crate) const ID_PROMPT: u64 = 2;

/// `Authentication required` in the ACP schema.
pub(crate) const ERR_AUTH_REQUIRED: i64 = -32000;
